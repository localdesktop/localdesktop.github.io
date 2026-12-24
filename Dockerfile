# Builds the release APK with `cargo apk`: Rust and the Android NDK, nothing else.
FROM rust:1-bookworm AS build

RUN rustup target add aarch64-linux-android

ARG NDK=android-ndk-r28
RUN curl -sSfLo /tmp/ndk.zip https://dl.google.com/android/repository/$NDK-linux.zip \
    && unzip -q /tmp/ndk.zip -d /opt \
    && rm /tmp/ndk.zip
ENV ANDROID_NDK_HOME=/opt/$NDK

COPY . /app
WORKDIR /app

RUN cargo apk --release

FROM scratch
COPY --from=build /app/target/apk/release/localdesktop.apk /
