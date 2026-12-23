#!/bin/sh
# Turns the renders into web files. sh scripts/roses/finish.sh <folder with still/ and seq/>
set -e
out=public/art
node -e 'require("sharp")(process.argv[1]).webp({ quality: 86, alphaQuality: 92 }).toFile(process.argv[2])' "$1/still/0149.png" $out/climbing-rose.webp &
bt709="-color_primaries bt709 -color_trc bt709 -colorspace bt709"
film() { # name, width, webm quality (higher is smaller), mp4 quality (higher is larger)
  # Chrome, Firefox and Edge
  ffmpeg -v error -y -framerate 25 -i "$dir/seq/%04d.png" -vf "scale=$2:-2:flags=lanczos:out_color_matrix=bt709:out_range=tv" -c:v libvpx-vp9 -pix_fmt yuva420p -crf $3 -b:v 0 -row-mt 1 -speed 2 $bt709 -an $out/$1.webm &
  # Safari. Left to itself ffmpeg tags these "gbr" and the pinks shift, so the tags are set by hand
  ffmpeg -v error -y -framerate 25 -i "$dir/seq/%04d.png" -vf "scale=$2:-2:flags=lanczos,premultiply=inplace=1,format=bgra,setparams=color_primaries=bt709:color_trc=iec61966-2-1:colorspace=bt709" -c:v hevc_videotoolbox -allow_sw 1 -alpha_quality 0.6 -q:v $4 -tag:v hvc1 -movflags +faststart+write_colr -an $out/$1.mp4 &
}
dir=$1
film rose-grow 880 45 48
film rose-grow-small 400 42 46
wait
ls -l $out/climbing-rose.webp $out/rose-grow*
