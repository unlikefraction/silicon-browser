# ffmpeg with only what recordings need: it reads H.264 in MP4 and writes AV1 in MP4.
# mpdecimate, which drops repeated frames, makes this build GPL. Built on the system the function runs on. Export it with deploy/release-recordings.py.
FROM public.ecr.aws/amazonlinux/amazonlinux:2023 AS build
RUN dnf install -y -q cmake diffutils gcc gcc-c++ gzip make pkgconf-pkg-config tar xz
WORKDIR /build
# The release signed by the FFmpeg release key, FCF986EA15E6E293A5644F10B4322F04D67658D8.
ADD --checksum=sha256:ca9648b3add91f598ae8fecdddc18d8e58adc210efff22fd14a3ed39664aa7da \
    https://ffmpeg.org/releases/ffmpeg-9.0.3.tar.xz ffmpeg.tar.xz
# Tag v4.2.0, commit 9292ec8e32bce26f781f277ec8739b53426c4300.
ADD --checksum=sha256:c7b13c4a84bd3751aa35fcc72be13e6875467e7c2216879251a486e5b1e4e740 \
    https://gitlab.com/AOMediaCodec/SVT-AV1/-/archive/v4.2.0/SVT-AV1-v4.2.0.tar.gz svt-av1.tar.gz
RUN mkdir ffmpeg svt-av1 \
    && tar -xJf ffmpeg.tar.xz -C ffmpeg --strip-components=1 \
    && tar -xzf svt-av1.tar.gz -C svt-av1 --strip-components=1
RUN cmake -S svt-av1 -B svt-av1/out -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DBUILD_APPS=OFF \
        -DCMAKE_INSTALL_PREFIX=/opt/av1 -DCMAKE_INSTALL_LIBDIR=lib \
    && cmake --build svt-av1/out --parallel "$(nproc)" --target install
RUN cd ffmpeg && PKG_CONFIG_PATH=/opt/av1/lib/pkgconfig ./configure \
        --enable-gpl --disable-everything --disable-autodetect --disable-network --disable-doc --disable-debug \
        --disable-ffplay --disable-ffprobe --pkg-config-flags=--static \
        --enable-libsvtav1 --enable-encoder=libsvtav1 --enable-decoder=h264 --enable-parser=h264 \
        --enable-demuxer=mov --enable-muxer=mp4 --enable-protocol=file,pipe \
        --enable-bsf=av1_metadata,extract_extradata,h264_mp4toannexb \
        --enable-filter=buffer,buffersink,format,fps,mpdecimate,null,scale,select,setpts \
    && make -j"$(nproc)" ffmpeg \
    && strip ffmpeg \
    && for name in mpdecimate fps format; do ./ffmpeg -hide_banner -filters | grep -q " $name " || exit 1; done \
    && ./ffmpeg -hide_banner -encoders | grep -q libsvtav1

FROM scratch
COPY --from=build /build/ffmpeg/ffmpeg /ffmpeg
COPY --from=build /build/ffmpeg/COPYING.GPLv2 /licenses/ffmpeg.txt
COPY --from=build /build/svt-av1/LICENSE.md /licenses/svt-av1.txt
COPY --from=build /build/svt-av1/PATENTS.md /licenses/svt-av1-patents.txt
