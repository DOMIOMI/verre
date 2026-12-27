//! The loaded speech and polishing models. Runs only inside the voice worker process.

use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};
use verre_agent_api::Result;

use super::{
    crispasr,
    engine_thread::{EngineThread, Pinned},
    expected_accelerator_for, hardware, native,
    protocol::{AccelReport, AsrKey, CleanupKey, Op, Output, State},
    EngineKind,
};
use crate::internal;

const ASR_GPU_HEADROOM_BYTES: u64 = 3_500 * 1024 * 1024;
const CLEANUP_GPU_HEADROOM_BYTES: u64 = 3_400 * 1024 * 1024;
const WARMUP_COEXIST_VRAM_BYTES: u64 = 3_600 * 1024 * 1024;

/// What the worker's serving loop drives. Tests stand in a fake for the models.
pub(super) trait Engines: Send + Sync + 'static {
    fn run(
        self: Arc<Self>,
        op: Op,
        body: Vec<u8>,
    ) -> impl Future<Output = Result<Output>> + Send + 'static;

    fn state(&self) -> State;
}

enum AsrEngine {
    Sherpa(native::NativeEngine),
    CrispAsr(crispasr::CrispAsrEngine),
}

struct WarmAsr {
    key: AsrKey,
    engine: Pinned<AsrEngine>,
    last_used: Instant,
}

struct WarmCleanup {
    key: CleanupKey,
    engine: Pinned<crispasr::CrispChatEngine>,
    last_used: Instant,
}

type CrispSlot = Mutex<Option<Arc<crispasr::CrispLibrary>>>;

pub(super) struct NativeEngines {
    crisp_lib: Arc<CrispSlot>,
    accel: Arc<Mutex<AccelReport>>,
    warm: Arc<AsyncMutex<Option<WarmAsr>>>,
    warm_cleanup: Arc<AsyncMutex<Option<WarmCleanup>>>,
    asr_thread: Arc<EngineThread>,
    cleanup_thread: Arc<EngineThread>,
}

impl Default for NativeEngines {
    fn default() -> Self {
        Self {
            crisp_lib: Default::default(),
            accel: Default::default(),
            warm: Default::default(),
            warm_cleanup: Default::default(),
            asr_thread: Arc::new(EngineThread::new("verre-voice-asr")),
            cleanup_thread: Arc::new(EngineThread::new("verre-voice-cleanup")),
        }
    }
}

impl Engines for NativeEngines {
    async fn run(self: Arc<Self>, op: Op, body: Vec<u8>) -> Result<Output> {
        match op {
            Op::Probe => Ok(Output::Accelerator(hardware::detect_accelerator())),
            Op::WarmAsr { key } => self.warm_asr(key).await.map(|()| Output::Done),
            Op::WarmCleanup { key } => self.warm_cleanup(key).await.map(|()| Output::Done),
            Op::Transcribe {
                key,
                language,
                vocabulary,
            } => self
                .transcribe(key, body, language, vocabulary)
                .await
                .map(Output::Text),
            Op::Polish {
                key,
                prompt,
                input,
                max_tokens,
            } => self
                .polish(key, prompt, input, max_tokens)
                .await
                .map(Output::Text),
            Op::Evict { max_idle_ms } => {
                self.evict_idle(Duration::from_millis(max_idle_ms));
                Ok(Output::Done)
            }
        }
    }

    fn state(&self) -> State {
        State {
            asr_loaded: self.warm.try_lock().map_or(true, |warm| warm.is_some()),
            cleanup_loaded: self
                .warm_cleanup
                .try_lock()
                .map_or(true, |warm| warm.is_some()),
            accel: self.accel.lock().unwrap().clone(),
        }
    }
}

impl NativeEngines {
    fn evict_idle(&self, max_idle: Duration) {
        if let Ok(mut warm) = self.warm.try_lock() {
            if warm
                .as_ref()
                .is_some_and(|engine| engine.last_used.elapsed() >= max_idle)
            {
                *warm = None;
            }
        }
        if let Ok(mut cleanup) = self.warm_cleanup.try_lock() {
            if cleanup
                .as_ref()
                .is_some_and(|engine| engine.last_used.elapsed() >= max_idle)
            {
                *cleanup = None;
            }
        }
    }

    /// Frees an idle local polishing model before loading GPU ASR when VRAM is tight, so neither
    /// spills into slow Windows WDDM shared system memory. Never hold both locks at once.
    async fn make_room_for_asr(&self, key: &AsrKey) {
        if let AsrKey::CrispAsr { lib_path, .. } = key {
            if let Some(dir) = lib_path.parent() {
                if hardware::cuda_free_vram_bytes(dir)
                    .is_some_and(|free| free < ASR_GPU_HEADROOM_BYTES)
                {
                    *self.warm_cleanup.lock().await = None;
                }
            }
        }
    }

    async fn warm_asr(&self, key: AsrKey) -> Result<()> {
        match self.warm.try_lock() {
            Ok(mut guard) => {
                if let Some(warm) = guard.as_mut().filter(|warm| warm.key == key) {
                    warm.last_used = Instant::now();
                    return Ok(());
                }
            }
            // Whoever holds it is already loading or using a model.
            Err(_) => return Ok(()),
        }
        self.make_room_for_asr(&key).await;
        let guard = Arc::clone(&self.warm).lock_owned().await;
        self.load_asr(guard, key).await.map(drop)
    }

    async fn load_asr(
        &self,
        mut guard: OwnedMutexGuard<Option<WarmAsr>>,
        key: AsrKey,
    ) -> Result<OwnedMutexGuard<Option<WarmAsr>>> {
        if let Some(warm) = guard.as_mut().filter(|warm| warm.key == key) {
            warm.last_used = Instant::now();
            return Ok(guard);
        }
        *guard = None;
        let crisp_lib = Arc::clone(&self.crisp_lib);
        let accel = Arc::clone(&self.accel);
        let owner = Arc::clone(&self.asr_thread);
        let (guard, loaded) = self
            .asr_thread
            .run(
                move || match load_warm_asr(key, &owner, &crisp_lib, &accel) {
                    Ok(engine) => {
                        *guard = Some(engine);
                        (guard, Ok(()))
                    }
                    Err(error) => (guard, Err(error)),
                },
            )
            .await?;
        loaded.map(|()| guard)
    }

    async fn transcribe(
        &self,
        key: AsrKey,
        wav_bytes: Vec<u8>,
        language: Option<String>,
        vocabulary: Vec<String>,
    ) -> Result<String> {
        let pcm = match &key {
            AsrKey::CrispAsr { .. } => Some(hardware::decode_wav_pcm16_f32(&wav_bytes)?.1),
            AsrKey::Sherpa { .. } => None,
        };
        let needs_load = self
            .warm
            .lock()
            .await
            .as_ref()
            .is_none_or(|warm| warm.key != key);
        if needs_load {
            self.make_room_for_asr(&key).await;
        }
        let guard = Arc::clone(&self.warm).lock_owned().await;
        let mut guard = self.load_asr(guard, key).await?;

        let accel = Arc::clone(&self.accel);
        let (_guard, result) = self
            .asr_thread
            .run(move || {
                let Some(warm) = guard.as_mut() else {
                    return (guard, Err(internal("Warm voice engine missing")));
                };
                let res = match &mut *warm.engine {
                    AsrEngine::Sherpa(engine) => engine.transcribe(&wav_bytes),
                    AsrEngine::CrispAsr(engine) => {
                        let samples = pcm.as_deref().unwrap_or(&[]);
                        let out = engine.transcribe(samples, language.as_deref(), &vocabulary);
                        if let Some(warning) = engine.fallback_warning() {
                            accel.lock().unwrap().asr_warning = Some(warning.to_owned());
                        }
                        out
                    }
                };
                warm.last_used = Instant::now();
                (guard, res)
            })
            .await?;
        result
    }

    async fn warm_cleanup(&self, key: CleanupKey) -> Result<()> {
        match self.warm_cleanup.try_lock() {
            Ok(mut guard) => {
                if let Some(warm) = guard.as_mut().filter(|warm| warm.key == key) {
                    warm.last_used = Instant::now();
                    return Ok(());
                }
            }
            Err(_) => return Ok(()),
        }
        // Only co-load the local polishing model during warmup when plenty of free VRAM remains
        // after ASR; otherwise let cleanup swap in on demand without WDDM spill.
        let can_coexist = key
            .lib_path
            .parent()
            .and_then(hardware::cuda_free_vram_bytes)
            .is_none_or(|free| free >= WARMUP_COEXIST_VRAM_BYTES);
        if !can_coexist {
            return Ok(());
        }
        let guard = Arc::clone(&self.warm_cleanup).lock_owned().await;
        self.load_cleanup(guard, key).await.map(drop)
    }

    async fn load_cleanup(
        &self,
        mut guard: OwnedMutexGuard<Option<WarmCleanup>>,
        key: CleanupKey,
    ) -> Result<OwnedMutexGuard<Option<WarmCleanup>>> {
        if let Some(warm) = guard.as_mut().filter(|warm| warm.key == key) {
            warm.last_used = Instant::now();
            return Ok(guard);
        }
        *guard = None;
        let crisp_lib = Arc::clone(&self.crisp_lib);
        let accel = Arc::clone(&self.accel);
        let owner = Arc::clone(&self.cleanup_thread);
        let (guard, loaded) = self
            .cleanup_thread
            .run(
                move || match load_warm_cleanup(key, &owner, &crisp_lib, &accel) {
                    Ok(warm) => {
                        *guard = Some(warm);
                        (guard, Ok(()))
                    }
                    Err(error) => (guard, Err(error)),
                },
            )
            .await?;
        loaded.map(|()| guard)
    }

    async fn polish(
        &self,
        key: CleanupKey,
        prompt: String,
        input: String,
        max_tokens: i32,
    ) -> Result<String> {
        // Free idle GPU ASR before loading the local polishing model when VRAM is tight so
        // Qwen3-4B stays inside real GPU VRAM rather than spilling into shared RAM.
        let needs_load = self
            .warm_cleanup
            .lock()
            .await
            .as_ref()
            .is_none_or(|warm| warm.key != key);
        if needs_load {
            if let Some(dir) = key.lib_path.parent() {
                if hardware::cuda_free_vram_bytes(dir)
                    .is_some_and(|free| free < CLEANUP_GPU_HEADROOM_BYTES)
                {
                    *self.warm.lock().await = None;
                }
            }
        }
        let guard = Arc::clone(&self.warm_cleanup).lock_owned().await;
        let mut guard = self.load_cleanup(guard, key).await?;
        let (_guard, result) = self
            .cleanup_thread
            .run(move || {
                let Some(warm) = guard.as_mut() else {
                    return (guard, Err(internal("Warm voice cleanup engine missing")));
                };
                let res = warm.engine.polish(&prompt, &input, max_tokens);
                warm.last_used = Instant::now();
                (guard, res)
            })
            .await?;
        result
    }
}

/// The library stays loaded for the life of the worker, which ends once no model is held.
fn acquire_crisp_lib(
    slot: &CrispSlot,
    lib_path: &std::path::Path,
) -> Result<Arc<crispasr::CrispLibrary>> {
    let mut guard = slot.lock().unwrap();
    if let Some(existing) = guard.as_ref() {
        if existing.path() == lib_path {
            return Ok(Arc::clone(existing));
        }
    }
    let loaded = crispasr::CrispLibrary::load(lib_path)?;
    *guard = Some(Arc::clone(&loaded));
    Ok(loaded)
}

fn load_warm_asr(
    key: AsrKey,
    owner: &Arc<EngineThread>,
    crisp_lib: &CrispSlot,
    accel: &Mutex<AccelReport>,
) -> Result<WarmAsr> {
    let engine = match &key {
        AsrKey::Sherpa {
            lib_path,
            files,
            punct_model,
            vad_model,
            language,
            hotwords,
            threads,
            ..
        } => {
            let loaded = native::NativeEngine::load(
                lib_path,
                files,
                punct_model.as_deref(),
                vad_model.as_deref(),
                language.as_deref(),
                hotwords,
                *threads,
            )?;
            {
                let mut report = accel.lock().unwrap();
                report.asr_backend = Some(hardware::Accelerator::Cpu);
                report.asr_warning = loaded.vad_warning().map(str::to_owned);
            }
            AsrEngine::Sherpa(loaded)
        }
        AsrKey::CrispAsr {
            lib_path,
            model_label,
            model_path,
            vad_model,
            threads,
        } => {
            let lib = acquire_crisp_lib(crisp_lib, lib_path)?;
            let expected =
                expected_accelerator_for(EngineKind::CrispAsr, hardware::detect_accelerator());
            let loaded = crispasr::CrispAsrEngine::load(
                lib,
                model_label,
                model_path,
                vad_model.as_deref(),
                expected,
                *threads,
            )?;
            {
                let mut report = accel.lock().unwrap();
                report.asr_backend = Some(loaded.active_backend());
                report.asr_warning = loaded.fallback_warning().map(str::to_owned);
            }
            AsrEngine::CrispAsr(loaded)
        }
    };
    Ok(WarmAsr {
        key,
        engine: Pinned::new(engine, Arc::clone(owner)),
        last_used: Instant::now(),
    })
}

fn load_warm_cleanup(
    key: CleanupKey,
    owner: &Arc<EngineThread>,
    crisp_lib: &CrispSlot,
    accel: &Mutex<AccelReport>,
) -> Result<WarmCleanup> {
    let lib = acquire_crisp_lib(crisp_lib, &key.lib_path)?;
    let expected = expected_accelerator_for(EngineKind::CrispAsr, hardware::detect_accelerator());
    let engine = crispasr::CrispChatEngine::load(lib, &key.model_path, expected, key.threads)?;
    {
        let mut report = accel.lock().unwrap();
        report.cleanup_backend = Some(engine.active_backend());
        report.cleanup_warning = engine.fallback_warning().map(str::to_owned);
    }
    Ok(WarmCleanup {
        key,
        engine: Pinned::new(engine, Arc::clone(owner)),
        last_used: Instant::now(),
    })
}
