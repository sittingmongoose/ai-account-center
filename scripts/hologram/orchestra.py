import base64
import hashlib
import json
from math import gcd
from pathlib import Path
import sys
from urllib.parse import quote
from urllib.request import urlopen

import numpy as np
from scipy.io import wavfile
from scipy.signal import butter, resample_poly, sosfiltfilt


root = Path(__file__).resolve().parents[2]
cache = Path(sys.argv[1]) if len(sys.argv) > 1 else root / 'target' / 'orchestra'
cache.mkdir(exist_ok=True, parents=True)
destination = root / 'web-dashboard' / 'hologram' / 'sound-bank.js'
rate = 24000
vsco = 'VSCO-2-CE/440300901dfe9275fd84e0b7763af1f8443ae62e'
vcsl = 'VCSL/c1ea7bcc3c7309650ab0da9d15c9cd1fbc4a4c7e'
studio = 'https://raw.githubusercontent.com/sgossner/'
bank = {}
steps = (
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45,
    50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230,
    253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963,
    1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024,
    3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623,
    27086, 29794, 32767,
)
index_change = (-1, -1, -1, -1, 2, 4, 6, 8)


def encode(x):
    output = bytearray(len(x)//2)
    estimate = index = 0
    residual = 0
    for i, value in enumerate(np.round(x*32767).astype(int).tolist()):
        step = steps[index]
        delta = value - estimate
        code = min(7, (abs(delta)*4)//step)
        shift = step//8 + (step if code & 4 else 0) + (step//2 if code & 2 else 0) + (step//4 if code & 1 else 0)
        estimate = min(32767, max(-32768, estimate + (-shift if delta < 0 else shift)))
        residual += (value-estimate)**2
        index = min(88, max(0, index + index_change[code]))
        output[i//2] |= (code | (8 if delta < 0 else 0)) << (4*(i % 2))
    snr = 10*np.log10(np.sum((x*32767)**2)/residual)
    if snr < 22:
        raise ValueError(f'Unacceptable quantization noise {snr:.1f} dB')
    return base64.b64encode(output).decode('ascii')


def recording(archive, path):
    url = studio + archive + '/' + quote(path)
    target = cache / (hashlib.sha256(url.encode()).hexdigest() + '.wav')
    if not target.exists():
        with urlopen(url, timeout=90) as response:
            data = response.read()
        if data[:4] != b'RIFF' or data[8:12] != b'WAVE':
            raise ValueError(path)
        target.write_bytes(data)
    fs, raw = wavfile.read(target)
    x = raw.astype(np.float64)
    if x.ndim > 1:
        x = x.mean(axis=1)
    divisor = gcd(rate, fs)
    x = resample_poly(x[:fs*5], rate//divisor, fs//divisor)
    x = sosfiltfilt(butter(3, 47, btype='highpass', fs=rate, output='sos'), x)
    width = rate//200
    envelope = np.std(x[:len(x)//width*width].reshape(-1, width), axis=1)
    onset = np.argmax(envelope > envelope.max()*.054)
    x = x[max(0, onset-3)*width:]
    x[:144] *= np.linspace(0, 1, 144)
    return x


def sustain(x, length, hz):
    size = int(rate*length)
    overlap = int(rate*.48)
    inlet = int(rate*.35)
    radius = round(rate/hz*1.6)
    window = x[inlet:inlet+overlap]
    candidate = x[size-overlap-radius:size+radius]
    delta = np.correlate(candidate, window, mode='valid').argmax() - radius
    size = (size+delta)//2*2
    y = x[:size].copy()
    w = .5-.5*np.cos(np.linspace(0, np.pi, overlap))
    tail = y[-overlap:]
    correlation = np.clip(np.corrcoef(tail, window)[0, 1], 0, 1)
    tail[:] = (tail*(1-w) + window*w)/np.sqrt(1-2*w*(1-w)*(1-correlation))
    return y, inlet+overlap


def part(name, archive, pattern, roots, length, loop=True):
    bank[name] = []
    for note, pitch in roots:
        x = recording(archive, pattern.replace('@', note))
        hz = 440 * 2 ** ((pitch - 69) / 12)
        if loop:
            x, repeat = sustain(x, length, hz)
        else:
            repeat = 0
            x = x[:int(length*rate)]
            x = x[:len(x)//2*2].copy()
            fade = min(len(x)//4, int(.16*rate))
            x[-fade:] *= np.linspace(1, 0, fade)
        x /= np.max(abs(x))/.94
        reference = x[int(.36*rate):] if loop else x[:int(.31*rate)]
        level = float(np.sqrt(np.mean(reference**2)))
        if level < .04:
            raise ValueError('Extreme crest factor: '+name+' '+note)
        bank[name].append([pitch, repeat, round(.56/level, 5), encode(x)])


part('cello', vsco, 'Strings/Cello Section/susvib/susvib_@_v1_1.wav',
     [('C1', 36), ('G1', 43), ('D2', 50)], 2.77)
part('viola', vsco, 'Strings/Viola Section/susvib/ViolaEns_susvib_@_v1_1.wav',
     [('C2', 48), ('G2', 55), ('D3', 62), ('A3', 69)], 2.62)
part('horn', vsco, 'Brass/F Horn/sus/MOHorn_sus_@_v1_1.wav',
     [('D2', 50), ('C3', 60), ('D4', 74)], 2.33)
part('flute', vsco, 'Woodwinds/Flute/susNV/LDFlute_susNV_@_v1_1.wav',
     [('C3', 60), ('A3', 69), ('E4', 76)], 2.36)
part('clarinet', vsco, 'Woodwinds/Clarinet/susLong/DCClar_susLong_@_v1_rr1_sum.wav',
     [('D2', 50), ('A#2', 58), ('F3', 65), ('A#3', 70)], 2.29)
part('pizzicato', vsco, 'Strings/Viola Section/pizz/ViolaEns_pizz_@_v1_rr1.wav',
     [('C2', 48), ('G2', 55), ('D3', 62)], 1.34, False)
part('harp', vsco, 'Strings/Harp/KSHarp_@_mf.wav',
     [('G3', 54.93), ('D4', 61.87), ('A4', 68.89)], 2.75, False)
part('marimba', vcsl, 'Idiophones/Struck Idiophones/Marimba/Marimba_hit_Outrigger_@_med_01.wav',
     [('G2', 55), ('F3', 65), ('C4', 72), ('G4', 79)], 1.65, False)
part('zither', vcsl, 'Chordophones/Zithers/Dan Tranh/Normal/@_mf_1.wav',
     [('F#3', 65.88), ('B3', 71), ('F#4', 78)], 2.3, False)
part('felt', vcsl, 'Chordophones/Zithers/Grand Piano, Steinway B/NoSus/JHPiano_NoSus_Close_@_vl2_rr1.wav',
     [('F#3', 53.98), ('C4', 60), ('F#4', 66), ('A#4', 70)], 3.25, False)
with destination.open('w') as output:
    output.write('export const sampleRate = '+str(rate)+';\nexport const orchestra = {\n')
    for name, sections in bank.items():
        output.write('  '+name+': [\n')
        for recording_data in sections:
            output.write('    '+json.dumps(recording_data)+',\n')
        output.write('  ],\n')
    output.write('};\n')
print(destination.name, destination.stat().st_size, 'bytes')
