"""Build the private flight layers from the user's BTTFV OIV sound effects."""
import argparse
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile

import numpy as np
import soundfile as sf
from scipy import signal

RATE = 48000
SECONDS = 16
rng = np.random.default_rng(88)


def clip(package, name, start, stop, low, high):
    path = 'content/scripts/BackToTheFutureV/Sounds/' + name + '.wav'
    samples, rate = sf.read(BytesIO(package.read(path)), always_2d=True)
    assert rate == RATE
    mono = samples[round(start*rate):round(stop*rate)].mean(axis=1)
    band = signal.butter(3, [low, high], fs=rate, btype='bandpass', output='sos')
    return signal.sosfiltfilt(band, mono)


def sustain(source, pitch):
    # Overlap staggered, slightly detuned segments to remove the original
    # attack and release without repeating an obvious two-second sound cue.
    pad = RATE
    result = np.zeros(SECONDS * RATE + 2 * pad)
    axis = np.arange(len(source))
    for offset in range(0, len(result)-pad, RATE//10):
        step = pitch * rng.uniform(.965, 1.035)
        length = int(RATE * rng.uniform(.37, .59))
        start = rng.uniform(0, len(source)-length*step)
        grain = np.interp(start + step*np.arange(length), axis, source)
        result[offset:offset+length] += grain * np.hanning(length)
    result = result[pad:-pad]
    return result / np.std(result)


def save(path, mix):
    # Smooth level variation and leave headroom for the separate one-shots.
    envelope = signal.sosfiltfilt(signal.butter(2, 3, fs=RATE, output='sos'), mix**2)
    pcm = .79 * np.tanh(.17 * mix / np.sqrt(np.maximum(envelope, .2)))
    ramp = np.linspace(0, 1, RATE//50)
    pcm[:len(ramp)] *= ramp
    pcm[-len(ramp):] *= ramp[::-1]
    sf.write(path, pcm, RATE, subtype='PCM_16')
    print(path.name, len(pcm)/RATE, 's, RMS', round(20*np.log10(np.std(pcm)), 1), 'dBFS')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('oiv', type=Path)
    parser.add_argument('out', type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    with ZipFile(args.oiv) as package:
        hover = clip(package, 'bttf2/hover/hoverUp', .18, 1.38, 90, 2600)
        idle = clip(package, 'general/engine/idle', .05, 3.25, 48, 260)
        jet = clip(package, 'bttf2/hover/boost', .11, 1.28, 90, 4600)
    save(args.out/'lift.wav', sustain(hover, .84) + .62*sustain(idle, 1.14))
    save(args.out/'thrust.wav', sustain(jet, .97) + .68*sustain(hover, 1.32))
