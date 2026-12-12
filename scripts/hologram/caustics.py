from pathlib import Path
from subprocess import run

import numpy as np


def refraction(side, samples=5):
    rng = np.random.default_rng(522571)
    size = side * samples
    spectrum = np.zeros((size, size // 2 + 1), np.complex128)
    kx = np.fft.rfftfreq(size) * size
    ky = (np.fft.fftfreq(size) * size)[:, None]
    weights = np.hypot(kx[:23], ky[:23, :])
    for block in [slice(1, 23), slice(-22, None)]:
        k = weights[1:] if block.start > 0 else weights[::-1][:-1]
        power = np.exp(-((k - 9) / 6) ** 2) / np.maximum(k ** 2, 1.)
        spectrum[block, :23] = (rng.normal(size=k.shape) + rng.normal(size=k.shape) * 1j) * power
    frames = []
    velocity = np.zeros_like(spectrum.real)
    velocity[1:23, :23] = np.sqrt(weights[1:])
    velocity[-22:, :23] = np.sqrt(weights[::-1][:-1])
    y = np.arange(size, dtype=np.float32)[:, None] / samples
    x = y.T
    for t in (0., .38, .79):
        front = spectrum * np.exp(1j * (velocity * t))
        gx, gy = [np.fft.irfft2(front * (1j * k)).astype('f') for k in (kx, ky)]
        scale = np.sqrt(np.mean(gx * gx + gy * gy)) / .156
        gx /= scale
        gy /= scale
        ratio = 1 / 1.334
        forward = 1 / np.sqrt(1 + gx * gx + gy * gy)
        bend = forward * (np.sqrt(1 - ratio ** 2 * (1 - forward ** 2)) - ratio * forward)
        depth = 103. * bend / (ratio + bend)
        u, v = x - gx * depth, y - gy * depth
        a, b = np.floor(u).astype('i'), np.floor(v).astype('i')
        du, dv = u - a, v - b
        light = np.zeros((side * side,))
        for dx, wx in [(0, 1-du), (1, du)]:
            for dy, wy in [(0, 1-dv), (1, dv)]:
                bins = ((a+dx) % side) + ((b+dy) % side) * side
                light += np.bincount(bins.ravel(), weights=(wx * wy).ravel(), minlength=side * side)
        light = light.reshape(side, side) / samples ** 2
        frames.append(np.clip(np.rint(104 * np.sqrt(light)), 0, 255).astype('uint8'))
    return np.stack(frames, 2)


if __name__ == '__main__':
    side = 384
    output = Path(__file__).resolve().parents[2] / 'web-dashboard/hologram/worlds/maps/caustic.webp'
    run(['ffmpeg', '-v', 'error', '-y', '-f', 'rawvideo', '-pixel_format', 'rgb24',
         '-video_size', f'{side}x{side}', '-i', 'pipe:0', '-frames:v', '1', '-c:v', 'libwebp',
         '-lossless', '1', '-compression_level', '6', str(output)], input=refraction(side)[::-1].tobytes(), check=True)
