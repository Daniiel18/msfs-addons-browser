/**
 * (v6.2.34) Short alert sound via Web Audio — no assets. Used on
 * detecting the day's OFP to draw the user's attention together with
 * the window focus. Two ascending "bell"-like tones.
 */
export function playPreflightChime(): void {
  try {
    const Ctx =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext })
        .webkitAudioContext;
    if (!Ctx) return;
    const ctx = new Ctx();
    const now = ctx.currentTime;
    const tone = (freq: number, start: number, dur: number) => {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "sine";
      osc.frequency.value = freq;
      gain.gain.setValueAtTime(0.0001, now + start);
      gain.gain.exponentialRampToValueAtTime(0.22, now + start + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, now + start + dur);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(now + start);
      osc.stop(now + start + dur + 0.02);
    };
    tone(660, 0, 0.18); // E5
    tone(880, 0.16, 0.28); // A5
    // Closes the context after playing so as not to leave it hanging.
    setTimeout(() => ctx.close().catch(() => {}), 800);
  } catch {
    /* silence if the browser blocks audio */
  }
}

/**
 * (05/12) A soft three-note chime for news about the pilot's reports: the
 * developer answered or marked one resolved. Distinct from the pre-flight
 * chime so the two are not confused.
 */
export function playNoticeChime(): void {
  try {
    const Ctx =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext })
        .webkitAudioContext;
    if (!Ctx) return;
    const ctx = new Ctx();
    const now = ctx.currentTime;
    const tone = (freq: number, start: number, dur: number, peak: number) => {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "triangle";
      osc.frequency.value = freq;
      gain.gain.setValueAtTime(0.0001, now + start);
      gain.gain.exponentialRampToValueAtTime(peak, now + start + 0.015);
      gain.gain.exponentialRampToValueAtTime(0.0001, now + start + dur);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(now + start);
      osc.stop(now + start + dur + 0.02);
    };
    tone(784, 0, 0.22, 0.18); // G5
    tone(988, 0.11, 0.24, 0.16); // B5
    tone(1319, 0.22, 0.5, 0.14); // E6
    setTimeout(() => ctx.close().catch(() => {}), 1000);
  } catch {
    /* silence if the webview blocks audio */
  }
}
