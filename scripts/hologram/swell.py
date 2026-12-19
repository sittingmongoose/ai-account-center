from pathlib import Path
from subprocess import run

import numpy as np


def waves(n):
    rng = np.random.default_rng(4237225810)
    axis = np.fft.fftfreq(n) * n
    u, v = np.meshgrid(axis, axis)
    length = np.maximum(.0001, np.hypot(u, v))
    wind = (.765*u-.644*v) / length
    power = np.exp(-(6/length)**2 - (length/112)**2) * (.10 + .90*wind**2) / length**4
    seed = rng.standard_normal((n, n))
    spectrum = np.fft.fft2(seed) * np.sqrt(power)
    phase = 2j * np.pi / n
    height = np.fft.ifft2(spectrum).real
    gx, gz = (np.fft.ifft2(spectrum * k * phase).real for k in (u, v))
    scale = np.sqrt(np.mean(gx*gx + gz*gz))
    displacement = np.stack((gx / scale, gz / scale, height / height.std()), axis=2)
    return np.clip(np.rint(128 + displacement * [49, 49, 39]), 0, 255).astype(np.uint8)


if __name__ == '__main__':
    side = 384
    field = waves(side)
    output = Path(__file__).resolve().parents[2] / 'web-dashboard/hologram/worlds/maps/northsea.webp'
    run(['ffmpeg', '-v', 'error', '-y', '-f', 'rawvideo', '-pixel_format', 'rgb24',
         '-video_size', f'{side}x{side}', '-i', 'pipe:0', '-frames:v', '1', '-c:v', 'libwebp',
         '-lossless', '1', '-compression_level', '6', str(output)], input=field[::-1].tobytes(), check=True)
