#!/usr/bin/env bash

# Shared target and QEMU selection for the launch wrappers.  Keep the
# architecture-specific machine/device knobs here so standalone wrappers and
# the xtask entrypoint agree on artifact locations and firmware boot mode.
MICROSYSTEM_ARCH="${ARCH:-aarch64}"
case "$MICROSYSTEM_ARCH" in
  aarch64)
    MICROSYSTEM_TARGET='aarch64-unknown-none-softfloat'
    MICROSYSTEM_QEMU_BINARY='qemu-system-aarch64'
    MICROSYSTEM_QEMU_PLATFORM_ARGS=(
      -machine 'virt-7.2,virtualization=on,gic-version=3,iommu=smmuv3'
      -cpu cortex-a72
    )
    MICROSYSTEM_QEMU_BOOT_ARGS=(
      -L /usr/lib/ipxe/qemu
      -no-reboot
      -semihosting-config enable=on,target=native
    )
    MICROSYSTEM_VIRTIO_PCI_OPTIONS='disable-legacy=on,iommu_platform=on,romfile=,'
    ;;
  riscv64)
    MICROSYSTEM_TARGET='riscv64gc-unknown-none-elf'
    MICROSYSTEM_QEMU_BINARY='qemu-system-riscv64'
    MICROSYSTEM_QEMU_PLATFORM_ARGS=(
      -machine 'virt,iommu-sys=on'
      -bios default
      -cpu rv64
    )
    MICROSYSTEM_QEMU_BOOT_ARGS=(
      -no-reboot
    )
    MICROSYSTEM_VIRTIO_PCI_OPTIONS='disable-legacy=on,iommu_platform=on,romfile=,'
    ;;
  x86_64)
    MICROSYSTEM_TARGET='x86_64-unknown-none'
    MICROSYSTEM_QEMU_BINARY='qemu-system-x86_64'
    MICROSYSTEM_QEMU_PLATFORM_ARGS=(
      -machine 'q35,kernel-irqchip=split'
      -global 'ICH9-LPC.acpi-pci-hotplug-with-bridge-support=off'
      -cpu 'qemu64,+x2apic'
      -device 'intel-iommu,intremap=on,caching-mode=on,device-iotlb=on'
      -device 'isa-debug-exit,iobase=0xf4,iosize=0x04'
    )
    MICROSYSTEM_QEMU_BOOT_ARGS=(
      -no-reboot
    )
    MICROSYSTEM_VIRTIO_PCI_OPTIONS='disable-legacy=on,iommu_platform=on,romfile=,'
    ;;
  *)
    echo "qemu-arch: ARCH must be aarch64, riscv64, or x86_64 (got $MICROSYSTEM_ARCH)" >&2
    return 2 2>/dev/null || exit 2
    ;;
esac

if [[ "$MICROSYSTEM_ARCH" == x86_64 ]]; then
  MICROSYSTEM_QEMU_BOOT_ARGS+=(-boot d -cdrom build/microsystem-x86_64.iso)
  MICROSYSTEM_QEMU_SUCCESS=33
else
  MICROSYSTEM_QEMU_BOOT_ARGS+=(-kernel "target/$MICROSYSTEM_TARGET/release/microsystem-kernel")
  MICROSYSTEM_QEMU_SUCCESS=0
fi
