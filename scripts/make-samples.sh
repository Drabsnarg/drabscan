#!/usr/bin/env bash
# Regenerates the tiny media samples in tests/fixtures.
# Every sample is a computer-generated test pattern or tone. Needs ffmpeg.
set -euo pipefail
cd "$(dirname "$0")/../tests/fixtures"

# Waits for every running encode and stops if one failed.
finish() { local job; for job in $(jobs -p); do wait "$job"; done; }
one() { ffmpeg -hide_banner -loglevel error -y -bitexact -threads 1 "$@"; }
small=(-f lavfi -i testsrc=size=64x64:rate=25 -frames:v 1)
hd=(-f lavfi -i color=c=gray:size=1920x1080:rate=25 -frames:v 1)
hr=(-f lavfi -i color=c=gray:size=256x120:rate=25 -frames:v 1)
sd=(-f lavfi -i color=c=gray:size=720x576:rate=25 -frames:v 1)
tone=(-f lavfi -i sine=frequency=440:duration=0.05)

one "${small[@]}" -c:v prores_ks -profile:v 3 -pix_fmt yuv422p10le prores_hq.mov &
one "${small[@]}" -c:v prores_ks -profile:v 0 -pix_fmt yuv422p10le prores_proxy.mov &
one "${small[@]}" -c:v prores_ks -profile:v 4 -pix_fmt yuva444p10le prores_4444.mov &
one "${small[@]}" -c:v prores_ks -profile:v 3 -pix_fmt yuv422p10le prores_hq.mxf &
one "${hr[@]}" -c:v dnxhd -profile:v dnxhr_hq -pix_fmt yuv422p dnxhr_hq.mov &
one "${hr[@]}" -c:v dnxhd -profile:v dnxhr_lb -pix_fmt yuv422p dnxhr_lb.mxf &
one "${hd[@]}" -c:v dnxhd -b:v 36M -pix_fmt yuv422p dnxhd.mov &
finish
one "${small[@]}" -c:v libx264 -pix_fmt yuv420p h264.mp4 &
one "${small[@]}" -c:v libx264 -pix_fmt yuv420p -movflags +faststart h264_faststart.mov &
one "${small[@]}" -c:v libx264 -pix_fmt yuv420p h264.mkv &
one "${small[@]}" -c:v libx264 -pix_fmt yuv420p h264.ts &
one "${small[@]}" -c:v libx264 -pix_fmt yuv420p -mpegts_m2ts_mode 1 h264.m2ts &
one "${small[@]}" -c:v libx265 -x265-params log-level=none -pix_fmt yuv420p hevc.mp4 &
one "${small[@]}" -c:v libx265 -x265-params log-level=none -pix_fmt yuv420p hevc.mkv &
finish
one "${sd[@]}" -c:v mpeg2video mpeg2.mxf &
one "${sd[@]}" -c:v mpeg2video mpeg2.mpg &
one "${sd[@]}" -c:v dvvideo -pix_fmt yuv420p dv.avi &
one "${small[@]}" -c:v ffv1 ffv1.mkv &
one "${small[@]}" -c:v libvpx-vp9 vp9.webm &
one "${small[@]}" -c:v wmv2 wmv2.wmv &
one "${small[@]}" -c:v cfhd -pix_fmt yuv422p10le cineform.mov &
one -f lavfi -i testsrc=size=64x64:rate=25 "${tone[@]}" -frames:v 1 -c:v mpeg4 -c:a pcm_s16le mpeg4_with_sound.mov &
finish
one "${tone[@]}" -c:a pcm_s24le tone.wav &
one "${tone[@]}" -c:a pcm_s16be tone.aiff &
one "${tone[@]}" -c:a aac tone.m4a &
one "${tone[@]}" -c:a flac tone.flac &
one "${tone[@]}" -c:a libmp3lame tone.mp3 &
one "${tone[@]}" -c:a pcm_s24le -ar 48000 -f mxf_opatom tone.mxf &
one "${tone[@]}" -c:a libopus tone.ogg &
one "${tone[@]}" -c:a pcm_s16le tone.w64 &
one "${tone[@]}" -c:a aac tone.aac &
one "${tone[@]}" -c:a mp2 tone.mp2 &
one "${small[@]}" -c:v libx264 -pix_fmt yuv420p h264.flv &
one "${small[@]}" -c:v libx264 -pix_fmt yuv420p -f vob h264.vob &
one "${sd[@]}" -c:v dvvideo -pix_fmt yuv420p -f dv dv.dv &
finish
# For what a file says about itself, beyond its codec.
clip() { ffmpeg -hide_banner -loglevel error -y -bitexact -threads 1 "$@"; }
pattern=(-f lavfi -i testsrc=size=64x64:rate=30000/1001)
clip "${pattern[@]}" "${tone[@]}" -frames:v 1 -c:v prores_ks -profile:v 3 -pix_fmt yuv422p10le \
    -c:a pcm_s24le -ac 2 -ar 48000 -metadata:s:a:0 language=eng -timecode '10:00:00;00' camera.mov &
clip "${pattern[@]}" "${tone[@]}" "${tone[@]}" -map 0 -map 1 -map 2 -frames:v 1 -c:v prores_ks \
    -profile:v 3 -pix_fmt yuv422p10le -c:a pcm_s24le -ar 48000 -timecode '10:00:00;00' camera.mxf &
clip -f lavfi -i testsrc=size=64x64:rate=50 -frames:v 2 -c:v libx265 -x265-params log-level=none \
    -pix_fmt yuv420p10le -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc \
    -tag:v hvc1 hdr.mp4 &
clip -f lavfi -i testsrc=size=64x64:rate=50 -frames:v 2 -c:v libx265 -x265-params log-level=none \
    -pix_fmt yuv420p10le -color_primaries bt2020 -color_trc arib-std-b67 -colorspace bt2020nc hlg.mkv &
clip -f lavfi -i color=c=gray:size=1920x1080:rate=25 -frames:v 30 -c:v libx264 -preset ultrafast \
    -flags +ilme+ildct -x264-params tff=1 fields.ts &
finish
clip -display_rotation -90 -i h264.mp4 -c copy turned.mp4
printf 'this is not a movie\n' > fake.mov
