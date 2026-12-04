# A private Mesa for the Debian/Ubuntu guests: Turnip on Qualcomm's KGSL (the only GPU device
# Android lets apps open) and Zink for OpenGL on top of it. It installs under
# /opt/androlomiri-mesa so it never collides with the distro's mesa package, which is built
# without KGSL support. Build for linux/arm64 (see build.sh).
#
# One build serves every flavor: it is built on the oldest base (Debian Trixie), and the newer
# glibc/libstdc++ of Forky and Resolute run it unchanged. Pass --build-arg BASE=... to build
# against another release.
ARG BASE=debian:trixie
FROM ${BASE}

ARG MESA_VERSION=26.2.5
ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential ca-certificates curl xz-utils patch pkg-config meson ninja-build \
    python3-mako python3-yaml python3-packaging python3-ply python3-setuptools bison flex glslang-tools \
    libwayland-dev libwayland-egl-backend-dev wayland-protocols libdrm-dev libglvnd-dev libvulkan-dev \
    libx11-dev libx11-xcb-dev libxext-dev libxfixes-dev libxdamage-dev libxrandr-dev libxxf86vm-dev \
    libxshmfence-dev libxcb1-dev libxcb-dri2-0-dev libxcb-dri3-dev libxcb-glx0-dev libxcb-present-dev \
    libxcb-randr0-dev libxcb-shm0-dev libxcb-sync-dev libxcb-xfixes0-dev x11proto-dev \
    libexpat1-dev libzstd-dev zlib1g-dev libelf-dev \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /mesa
RUN curl -fsSL https://archive.mesa3d.org/mesa-${MESA_VERSION}.tar.xz | tar xJ --strip-components=1
COPY *.patch /patches/
# A distinct version keeps libgallium's soname apart from the distro's, should both end up in
# one process. softpipe is only there so a Zink failure degrades to slow software rendering
# rather than no OpenGL at all; llvmpipe would tie the build to the guest's LLVM version.
RUN for patch in /patches/*.patch; do patch -p1 < "$patch"; done && \
    echo "${MESA_VERSION}-androlomiri" > VERSION

RUN meson setup out \
    -Dprefix=/opt/androlomiri-mesa -Dlibdir=lib -Dbuildtype=release -Db_ndebug=true \
    -Dc_link_args=-Wl,-rpath,/opt/androlomiri-mesa/lib \
    -Dcpp_link_args=-Wl,-rpath,/opt/androlomiri-mesa/lib \
    -Dplatforms=x11,wayland -Dgallium-drivers=zink,softpipe -Dvulkan-drivers=freedreno \
    -Dfreedreno-kmds=kgsl -Dopengl=true -Degl=enabled -Dglx=dri -Dgles1=disabled -Dgles2=enabled \
    -Dgbm=disabled -Dglvnd=enabled -Dglvnd-vendor-name=androlomiri -Dllvm=disabled \
    -Dlmsensors=disabled -Dvalgrind=disabled -Dlibunwind=disabled -Dspirv-tools=disabled \
    -Dvulkan-layers= -Dvideo-codecs= -Dgallium-va=disabled -Dgallium-rusticl=false \
    -Dteflon=false -Dmicrosoft-clc=disabled -Dzstd=enabled -Dexpat=enabled && \
    ninja -C out && DESTDIR=/stage ninja -C out install

COPY vkprobe.c env.sh /extra/
RUN cd /stage/opt/androlomiri-mesa && \
    # Meson builds libarchive and libxml2 from its bundled fallbacks when the -dev packages are
    # missing, and installs them (and their tools) next to Mesa. Nothing in Mesa links them.
    rm -rf include lib/pkgconfig bin/bsdcat bin/bsdcpio bin/bsdtar bin/xmllint lib/libarchive* lib/libxml2* && \
    mkdir -p bin && gcc -O2 -Wall -o bin/vkprobe /extra/vkprobe.c -ldl && \
    cp /extra/env.sh env.sh && \
    sed -i 's|"libEGL_androlomiri.so.0"|"/opt/androlomiri-mesa/lib/libEGL_androlomiri.so.0"|' \
    share/glvnd/egl_vendor.d/50_androlomiri.json && \
    find . -type f \( -name '*.so*' -o -path ./bin/vkprobe \) -exec strip --strip-unneeded {} + && \
    echo "mesa ${MESA_VERSION}-androlomiri" > VERSION && \
    tar -C /stage -cJf /guest-mesa.tar.xz opt
