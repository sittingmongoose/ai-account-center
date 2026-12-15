const schedulingLead = .012;

function phraseTime(elapsed, duration) {
  const phase = elapsed % duration;
  return duration - phase <= Number.EPSILON * 2 * elapsed ? 0 : phase;
}

function beatDistance(song, time) {
  let position = phraseTime(Math.max(0, time - song.start) + song.offset, song.duration);
  for (const tempo of song.tempi) {
    const beat = 60 / tempo;
    const bar = beat * song.meter;
    if (position < bar) {
      const step = beat / Math.ceil(beat / .22);
      const toBeat = beat - position % beat;
      return toBeat < .25 - schedulingLead ? toBeat : step - position % step;
    }
    position -= bar;
  }
  return 0;
}

export function scoreChange(song, now) {
  const ready = now + schedulingLead;
  return song ? ready + beatDistance(song, ready) : ready;
}

export function score(context, destination, bank, kind, start, offset = 0) {
  const recording = bank.clips.get(kind);
  const { meter, tempi } = bank;
  const { duration } = recording;
  const source = context.createBufferSource();
  source.connect(destination);
  recording.play(source, start, offset);
  return {
    start, duration, meter, tempi, offset,
    position(time) {
      return phraseTime(Math.max(0, time - start) + offset, duration);
    },
    stop() {
      source.stop();
      source.disconnect();
    },
  };
}
