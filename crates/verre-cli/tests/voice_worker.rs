//! The `verre` binary doubles as the voice worker, before it parses arguments or starts a runtime.

use std::{
    io::Read,
    process::{Command, Stdio},
};

#[test]
fn serves_as_the_voice_worker_until_its_input_closes() {
    let mut worker = Command::new(env!("CARGO_BIN_EXE_verre"))
        .arg("--verre-voice-worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    drop(worker.stdin.take());
    let mut output = Vec::new();
    worker
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut output)
        .unwrap();
    assert!(worker.wait().unwrap().success());
    assert_eq!(output, b"\0verre-voice-worker/1\n");
}
