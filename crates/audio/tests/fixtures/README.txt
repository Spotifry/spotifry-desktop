Test fixtures, made once with ffmpeg (tests never call ffmpeg). Run in this folder:

ffmpeg -f lavfi -i sine=f=1000:sample_rate=44100:d=1 -metadata title="Kala Biru" -metadata artist=Hindia -sample_fmt s16 sine.flac
ffmpeg -f lavfi -i sine=f=1000:sample_rate=96000:d=0.5 -sample_fmt s32 -bits_per_raw_sample 24 sine24.flac
ffmpeg -f lavfi -i sine=f=1000:d=1 -c:a aac -b:a 128k sine.m4a
ffmpeg -f lavfi -i sine=f=1000:d=1 -c:a libopus -b:a 64k sine.webm
ffmpeg -f lavfi -i sine=f=1000:d=1 -c:a libopus -b:a 64k sine.opus
ffmpeg -f lavfi -i sine=f=1000:d=1 -c:a libmp3lame -b:a 128k -metadata title="Morning Light" -metadata artist="Nadin Amizah" sine.mp3
ffmpeg -f lavfi -i sine=f=1000:d=1 -c:a libvorbis sine.ogg
ffmpeg -f lavfi -i color=c=teal:s=64x64 -frames:v 1 cover.png
ffmpeg -f lavfi -i sine=f=550:d=1 -i cover.png -map 0:a -map 1 -c:v png -disposition:v attached_pic -metadata title="Sore Hari" -metadata artist=Barasuara with-cover.mp3
head -c 4000 /dev/urandom > damaged.m4a
