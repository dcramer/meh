#!/bin/sh

set -eu
cd "$(dirname "$0")"

fail() { echo "$*" >&2; exit 1; }

kept=${XDG_CACHE_HOME:-$HOME/.cache}/meh-dev/verify
node=$(cat ../../.node-version)
source=https://cloud-images.ubuntu.com/releases/noble/release
image=ubuntu-24.04-server-cloudimg-amd64.img
mkdir -p "$kept"
rm -f "$kept/linux.log" "$kept/linux.recipe"
[ -f "$kept/key" ] || ssh-keygen -q -t ed25519 -N '' -f "$kept/key" -C verify
docker run --rm --user "$(id -u):$(stat -c %g /dev/kvm)" --device /dev/kvm --env HOME=/tmp \
  --volume "$PWD/linux-setup.yaml:/setup.yaml:ro" --volume "$kept:/kept" --workdir /tmp meh-verify sh -euc '
    curl -fsSL --remote-name "$1/$2"
    curl -fsSL "$1/SHA256SUMS" | grep " \*$2\$" | sha256sum -c
    echo "#cloud-config" > user-data
    sed "s|@KEY@|$(cat /kept/key.pub)|; s|@NODE@|$3|g" /setup.yaml >> user-data
    cloud-localds seed.img user-data
    qemu-img resize -q "$2" 30G
    timeout 1800 qemu-system-x86_64 -enable-kvm -cpu host -smp "$(nproc)" -m 8G -display none -serial file:/kept/linux.log \
      -drive "file=$2,if=virtio,cache=unsafe,discard=unmap" -drive file=seed.img,if=virtio,format=raw \
      -nic user,model=virtio
    grep -q meh-prepared /kept/linux.log
    qemu-img convert -O qcow2 "$2" /kept/linux.qcow2.new
    mv /kept/linux.qcow2.new /kept/linux.qcow2
  ' sh "$source" "$image" "$node" || fail "couldn't make the Linux image. $kept/linux.log says why"
ls -lh "$kept/linux.qcow2"
