from array import array
import hashlib
import math
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import wave

root = Path(__file__).resolve().parents[2] / 'web-dashboard' / 'hologram'
worlds = ('skyline', 'columns', 'ribbon', 'heat', 'stack', 'deck', 'ring', 'beams')
gestures = ('on', 'tap', 'style', 'chart', 'replay', 'grab', 'expand', 'collapse', 'spin')
rate = 44100
guard = rate * 7 // 100
silence = rate // 20


def sound(path, channels):
    if path.suffix != '.wav':
        return subprocess.check_output(['ffmpeg', '-nostdin', '-v', 'error', '-i', str(path), '-ac', str(channels), '-ar', str(rate), '-f', 's16le', '-'])
    with wave.open(str(path), 'rb') as wav:
        if wav.getsampwidth() == 2 and wav.getframerate() == rate and wav.getnchannels() == channels:
            return wav.readframes(wav.getnframes())
    return subprocess.check_output([
        'ffmpeg', '-nostdin', '-v', 'error', '-i', str(path), '-ac', str(channels),
        '-ar', str(rate), '-f', 's16le', '-'
    ])


def tame_peaks(sample):
    pcm = array('h', sample)
    if sys.byteorder != 'little':
        pcm.byteswap()
    for i, x in enumerate(pcm):
        if abs(x) > 13762:
            y = 13762 + 4194 * math.tanh((abs(x) - 13762) / 4194)
            pcm[i] = round(y if x > 0 else -y)
    if sys.byteorder != 'little':
        pcm.byteswap()
    return pcm.tobytes()


def write_reel(directory, name, clips, channels=1):
    stride = 2 * channels
    data = bytearray()
    points = {}
    for key, path, loop in clips:
        sample = sound(path, channels)
        if channels == 1:
            sample = tame_peaks(sample)
        frames = len(sample) // stride
        if frames < 400 or (loop and frames < guard * 2) or key in points:
            raise ValueError(f'Bad recording {path}')
        data.extend(bytes(silence * stride))
        if loop:
            data.extend(sample[-guard * stride:])
        points[key] = [len(data) // stride, frames, loop]
        data.extend(sample)
        if loop:
            data.extend(sample[:guard * stride])
    if not points:
        raise ValueError(f'Empty reel {name}')
    data.extend(bytes(silence * stride))
    data.extend(bytes((576 - len(data) // stride) % 1152 * stride))
    with tempfile.TemporaryDirectory() as scratch:
        dest = Path(scratch) / f'{name}.mp3'
        subprocess.run([
            'ffmpeg', '-nostdin', '-v', 'error', '-f', 's16le', '-ar', str(rate),
            '-ac', str(channels), '-i', '-', '-codec:a', 'libmp3lame', '-q:a',
            '3' if channels == 2 else '4', '-write_xing', '1',
            '-id3v2_version', '0', '-map_metadata', '-1', str(dest)
        ], input=data, check=True)
        audio = dest.read_bytes()
        decoded = len(sound(dest, channels))
        if decoded != len(data):
            raise ValueError(f'Unexpected MP3 duration for {name} offset {decoded-len(data)}, tail {len(data)//stride%1152}')
    (directory / f'{name}.mp3').write_bytes(audio)
    digest = hashlib.sha256(audio).hexdigest()
    print(name, len(audio), len(points), round(len(data) / stride / rate, 2), flush=True)
    return dict(url=f'/pkg/{digest[:12]}/{name}.mp3', bytes=len(audio), frames=len(data) // stride,
                channels=channels, loopPadding=guard if any(clip[2] for clip in points.values()) else 0, clips=points)


def produce(source):
    manifest = json.loads((source / 'manifest.json').read_text())
    directory = root / 'recordings'
    directory.mkdir(exist_ok=True)
    music = {}
    ambience = {}
    interactions = []
    for kind in worlds:
        track = manifest['music'][kind]
        music[kind] = write_reel(directory, f'score-{kind}', [(kind, source / track['file'], True)], 2)
        for k in ('title', 'meter', 'tempi'):
            music[kind][k] = track[k]
        voices = []
        for name, info in sorted(manifest['samples'].items()):
            group = info['kind']
            if kind in (group if isinstance(group, list) else [group]):
                voices.append((name, source / info['file'], info['loop']))
        ambience[kind] = write_reel(directory, f'field-{kind}', voices)
        for name in gestures:
            interactions.append((f'{kind}-{name}', source / manifest['cues'][kind][name]['file'], False))
    sounds = write_reel(directory, 'touch', interactions)
    output = dict(music=music, ambience=ambience, sounds=sounds)
    (root / 'recordings.js').write_text('export const reels = ' + json.dumps(output, indent=2) + ';\n')


if __name__ == '__main__':
    produce(Path(sys.argv[1]))
