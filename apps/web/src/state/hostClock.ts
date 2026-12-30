let offset = 0;

/** Takes the host's clock as the reference, so a device whose own clock is off still counts down
 * to the host's deadlines correctly. */
export function syncHostClock(hostTime: number | undefined) {
  offset = hostTime ? hostTime - Date.now() : 0;
}

export function hostNow() {
  return Date.now() + offset;
}
