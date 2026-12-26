Petites vidéos de test (96 × 64, coin haut-gauche rouge, le reste bleu), une
par codec, et une photo AVIF. Faites avec ffmpeg 9.1 :

```bash
SRC="color=c=blue:s=96x64:d=0.2:r=10,drawbox=x=0:y=0:w=24:h=16:color=red:t=fill"
ff() { ffmpeg -nostdin -loglevel error -y -f lavfi -i "$SRC" "$@"; }
ff -c:v libx264 -profile:v high -pix_fmt yuv420p -frames:v 2 h264.mp4
ffmpeg -y -display_rotation 90 -i h264.mp4 -c copy h264-portrait.mp4
ff -c:v libx265 -pix_fmt yuv420p10le -tag:v hvc1 -frames:v 2 hevc10.mov
ff -c:v prores_ks -profile:v 3 -frames:v 1 prores.mov
ff -c:v libsvtav1 -pix_fmt yuv420p -frames:v 2 av1.mp4
ff -c:v libvpx-vp9 -pix_fmt yuv420p -frames:v 2 vp9.mp4
ff -c:v mpeg4 -q:v 3 -frames:v 2 mpeg4.3gp
ff -c:v mpeg4 -vtag XVID -q:v 3 -frames:v 2 xvid.avi
ff -c:v mjpeg -q:v 3 -frames:v 2 mjpeg.avi
ff -c:v mjpeg -q:v 3 -frames:v 2 mjpeg.mov
ff -frames:v 1 -c:v libsvtav1 -pix_fmt yuv420p image.avif
# Encodées par macOS, comme un iPhone (HEVC 10 bits, H.264) :
ff -c:v prores_ks -frames:v 2 src.mov
avconvert --source src.mov --preset PresetHEVCHighestQuality --output apple-hevc10.mov
avconvert --source src.mov --preset PresetHighestQuality --output apple-h264.mov
# Couleurs BT.709 déclarées : moitié magenta, moitié vert.
ffmpeg -y -f lavfi -i "color=c=0x00FF00:s=96x64:d=0.2:r=10,drawbox=x=0:y=0:w=48:h=64:color=0xFF00FF:t=fill" \
  -vf "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p" -colorspace bt709 -color_primaries bt709 \
  -color_trc bt709 -color_range tv -c:v libx264 -frames:v 2 -movflags +write_colr h264-bt709.mov
# H.263 n'accepte que certaines tailles : 128 × 96.
ffmpeg -y -f lavfi -i "color=c=blue:s=128x96:d=0.2:r=10,drawbox=x=0:y=0:w=32:h=24:color=red:t=fill" -c:v h263 -frames:v 2 h263.3gp
```
