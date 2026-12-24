# The NDK's prebuilt tools are x86_64 Linux binaries.
build-docker:
	docker build --platform linux/amd64 -o . .
