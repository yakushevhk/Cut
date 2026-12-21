#!/bin/bash
# Procedurally synthesize the bundled SFX library with ffmpeg — no external
# assets, every sound is generated from oscillators/noise so the library is
# self-contained and license-free. Re-run to regenerate assets/sounds/.
set -e
if [ "${1:-}" = "--help" ]; then
  echo "usage: generate-sounds.sh"
  exit 0
fi
if [ "$#" -ne 0 ]; then
  echo "usage: generate-sounds.sh" >&2
  exit 2
fi

cd "$(dirname "$0")/../assets/sounds"

# click — short filtered noise tick
ffmpeg -y -v error -f lavfi -i "anoisesrc=color=white:duration=0.06:seed=101" \
  -af "highpass=f=2000,volume='min(1,t*200)*(1-t/0.06)':eval=frame" click.wav

# pop — pitch-dropping sine burst
ffmpeg -y -v error -f lavfi -i "sine=frequency=400:duration=0.15" \
  -af "vibrato=f=30:d=0.9,volume='min(1,t*100)*(1-t/0.15)':eval=frame" pop.wav

# ding — bell-ish sine pair with exponential decay
ffmpeg -y -v error -f lavfi -i "sine=frequency=880:duration=1.2" \
  -f lavfi -i "sine=frequency=1320:duration=1.2" \
  -filter_complex "[0][1]amix=inputs=2:weights=1|0.4,volume='exp(-4*t)':eval=frame" ding.wav

# whoosh — bandpassed noise sweep up
ffmpeg -y -v error -f lavfi -i "anoisesrc=color=pink:duration=0.7:seed=102" \
  -af "bandpass=f=1200:w=800,volume='sin(3.14159*t/0.7)':eval=frame" whoosh.wav

# riser — rising tone build-up
ffmpeg -y -v error -f lavfi -i "sine=frequency=220:duration=1.5" \
  -af "vibrato=f=1.5:d=0.95,volume='t/1.5':eval=frame" riser.wav

# thud — low sine thump
ffmpeg -y -v error -f lavfi -i "sine=frequency=80:duration=0.35" \
  -af "volume='exp(-9*t)':eval=frame" thud.wav

# beep — classic ui beep
ffmpeg -y -v error -f lavfi -i "sine=frequency=1000:duration=0.18" \
  -af "volume='min(1,t*80)*(1-t/0.18)':eval=frame" beep.wav

# shutter — camera double-click
ffmpeg -y -v error -f lavfi -i "anoisesrc=color=white:duration=0.05:seed=103" \
  -af "highpass=f=1500,volume=2" shutter.wav

# swoosh — downward noise sweep
ffmpeg -y -v error -f lavfi -i "anoisesrc=color=pink:duration=0.5:seed=104" \
  -af "bandpass=f=600:w=500,volume='sin(3.14159*t/0.5)':eval=frame" swoosh.wav

# chime — soft major third
ffmpeg -y -v error -f lavfi -i "sine=frequency=523:duration=1.0" \
  -f lavfi -i "sine=frequency=659:duration=1.0" \
  -filter_complex "[0][1]amix=inputs=2,volume='exp(-3*t)':eval=frame" chime.wav

echo "generated: $(ls *.wav | wc -l) sounds"
