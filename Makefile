IMAGE ?= microsystem-dev:rust-1.97.1
DOCKER ?= docker
ARCH ?= aarch64
VALID_ARCHES := aarch64 riscv64 x86_64
ifneq ($(filter $(ARCH),$(VALID_ARCHES)),$(ARCH))
$(error ARCH must be aarch64, riscv64, or x86_64 (got $(ARCH)))
endif

RUN = $(DOCKER) run --rm -e ARCH=$(ARCH) -e MICROSYSTEM_DISK_PATH -e MICROSYSTEM_CONTAINER=1 \
    -e MICROSYSTEM_DESKTOP_ROUNDS -e MICROSYSTEM_HOTPLUG_ROUNDS -e MICROSYSTEM_IDENTITY_ROUNDS \
    -e MICROSYSTEM_SOAK_ROUNDS -e MICROSYSTEM_SOAK_PERIOD -e MICROSYSTEM_BENCH_SSH \
    -e MICROSYSTEM_BENCH_WRITES -e RUSTUP_TOOLCHAIN=1.97.1 \
    -v $(CURDIR):/workspace -w /workspace $(IMAGE)

.PHONY: image build run gui ssh test test-recovery test-flush test-perf test-soak test-desktop test-vfs test-network test-identity fsck clean

image:
	DOCKER=$(DOCKER) IMAGE=$(IMAGE) scripts/build-image.sh

build: image
	$(RUN) cargo run -p xtask -- build

run: build
	$(DOCKER) run --rm -it -p 127.0.0.1:$${SSH_PORT:-2222}:2222 -e ARCH=$(ARCH) -e MICROSYSTEM_DISK_PATH -e MICROSYSTEM_CONTAINER=1 -e RUSTUP_TOOLCHAIN=1.97.1 -v $(CURDIR):/workspace -w /workspace $(IMAGE) cargo run -p xtask -- qemu

gui: build
	$(DOCKER) run --rm -it -p 127.0.0.1:$${GUI_PORT:-5900}:5900 -p 127.0.0.1:$${SSH_PORT:-2222}:2222 -e ARCH=$(ARCH) -e MICROSYSTEM_DISK_PATH -e MICROSYSTEM_CONTAINER=1 -e GUI_PORT=$${GUI_PORT:-5900} -e SSH_PORT=$${SSH_PORT:-2222} -e RUSTUP_TOOLCHAIN=1.97.1 -v $(CURDIR):/workspace -w /workspace $(IMAGE) cargo run -p xtask -- gui

ssh:
	ssh -F /dev/null -T -p $${SSH_PORT:-2222} -i build/ssh/id_ed25519 -o IdentitiesOnly=yes -o StrictHostKeyChecking=accept-new micro@127.0.0.1

test: build
	$(RUN) cargo run -p xtask -- test

test-recovery: build
	$(RUN) python3 scripts/service-recovery-qemu.py

test-flush: build
	$(RUN) env MICROSYSTEM_RECOVERY_FLUSH_ONLY=1 MICROSYSTEM_RECOVERY_ARTIFACT=flush-recovery python3 scripts/service-recovery-qemu.py
	$(RUN) target/release/mfsctl fsck target/flush-recovery.img

test-perf: build
	$(RUN) env MICROSYSTEM_RECOVERY_PERF_ONLY=1 MICROSYSTEM_RECOVERY_ARTIFACT=desktop-perf python3 scripts/service-recovery-qemu.py

test-soak: build
	$(RUN) env MICROSYSTEM_RECOVERY_SOAK_ONLY=1 python3 scripts/service-recovery-qemu.py

test-desktop: build
	$(RUN) env MICROSYSTEM_RECOVERY_DESKTOP_ONLY=1 python3 scripts/service-recovery-qemu.py

test-vfs: build
	$(RUN) env MICROSYSTEM_RECOVERY_VFS_ONLY=1 python3 scripts/service-recovery-qemu.py

test-network: build
	$(RUN) env MICROSYSTEM_RECOVERY_NETWORK_ONLY=1 python3 scripts/service-recovery-qemu.py

test-identity: build
	$(RUN) env MICROSYSTEM_RECOVERY_IDENTITY_ONLY=1 python3 scripts/service-recovery-qemu.py

fsck: build
	$(RUN) cargo run -p xtask -- fsck

clean:
	$(RUN) cargo clean

MOBILE_SCALE ?= 2
MOBILE_PORT ?= 5901
MOBILE_RUN = $(DOCKER) run --rm -e MICROSYSTEM_MOBILE=$(MOBILE_SCALE) -e MICROSYSTEM_CONTAINER=1 -e RUSTUP_TOOLCHAIN=1.97.1 -v $(CURDIR):/workspace -w /workspace

.PHONY: build-mobile run-mobile test-mobile test-mobile-interaction test-mobile-platform test-mobile-perf
build-mobile: image
	$(MOBILE_RUN) $(IMAGE) scripts/mobile.sh build

run-mobile: image
	$(MOBILE_RUN) -it -p 127.0.0.1:$(MOBILE_PORT):5900 -e GUI_PORT=$(MOBILE_PORT) $(IMAGE) scripts/mobile.sh run

test-mobile: image
	$(MOBILE_RUN) $(IMAGE) scripts/mobile.sh test

test-mobile-interaction: image
	$(MOBILE_RUN) $(IMAGE) scripts/mobile.sh test --interaction-only

test-mobile-platform: image
	$(MOBILE_RUN) $(IMAGE) scripts/mobile.sh test --platform-only

test-mobile-perf: image
	$(MOBILE_RUN) $(IMAGE) scripts/mobile.sh test --perf

.PHONY: test-mobile-resources test-mobile-power test-mobile-update test-mobile-soak
test-mobile-resources: image
	$(MOBILE_RUN) $(IMAGE) scripts/mobile.sh test --resources-only

test-mobile-power: image
	$(MOBILE_RUN) $(IMAGE) scripts/mobile.sh test --power-only

test-mobile-update: image
	$(MOBILE_RUN) $(IMAGE) scripts/mobile.sh test --update-only

test-mobile-soak: image
	$(MOBILE_RUN) $(IMAGE) scripts/mobile.sh test --soak
