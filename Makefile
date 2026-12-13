build:
	cargo apk --release

# The NDK's prebuilt tools are x86_64 Linux binaries.
build-docker:
	docker build --platform linux/amd64 -t localdesktop-build-image .
	docker create --name localdesktop-build-container localdesktop-build-image
	docker cp localdesktop-build-container:/app/target/apk/release/localdesktop.apk ./localdesktop.apk
	docker rm localdesktop-build-container
	docker rmi localdesktop-build-image
