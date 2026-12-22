#!/bin/sh

set -eu
cd "$(dirname "$0")"

fail() { echo "$*" >&2; exit 1; }

kept=${XDG_CACHE_HOME:-$HOME/.cache}/meh-dev/verify
trial='https://go.microsoft.com/fwlink/?linkid=2334167&clcid=0x409&culture=en-us&country=us'
iso=windows-11-trial.iso
mkdir -p "$kept"
rm -f "$kept/windows.log" "$kept/windows.recipe"
[ -f "$kept/$iso" ] || {
  echo "downloading Microsoft's trial of Windows 11, 7 GB"
  rm -f "$kept/$iso.part"
  curl -fsSL --retry 5 --speed-limit 10000 --speed-time 60 -C - -o "$kept/$iso.part" "$trial"
  mv "$kept/$iso.part" "$kept/$iso"
}
name=meh-verify-windows-image-$$
trap 'docker rm -f "$name" > /dev/null 2>&1; rm -f "$kept"/windows.*.new "$kept"/windows.qcow2.done' EXIT
trap 'exit 1' HUP INT TERM
docker run --rm --init --name "$name" --network none --cap-drop ALL --security-opt no-new-privileges --memory 10g --cpus 8 \
  --user "$(id -u):$(stat -c %g /dev/kvm)" --device /dev/kvm --env HOME=/tmp \
  --volume "$PWD:/verify:ro" --volume "$kept:/kept" --workdir /tmp meh-verify sh -euc '
    genisoimage -quiet -J -r -V ANSWERS -o answers.iso /verify/windows
    qemu-img create -q -f qcow2 /kept/windows.qcow2.new 40G
    cp /usr/share/OVMF/OVMF_VARS_4M.fd /kept/windows.vars.new
    timeout -k 30 2400 qemu-system-x86_64 -machine q35 -enable-kvm -cpu host,hv_relaxed,hv_vapic,hv_spinlocks=0x1fff,hv_time -smp 8 -m 8G -display none \
      -drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd -drive if=pflash,format=raw,file=/kept/windows.vars.new \
      -drive id=disk,if=none,file=/kept/windows.qcow2.new,cache=unsafe,discard=unmap -device ide-hd,drive=disk,bus=ide.0,rotation_rate=1,bootindex=1 \
      -drive "id=setup,if=none,media=cdrom,readonly=on,file=/kept/$1" -device ide-cd,drive=setup,bus=ide.1,bootindex=2 \
      -drive id=answers,if=none,media=cdrom,readonly=on,file=answers.iso -device ide-cd,drive=answers,bus=ide.2 \
      -vga none -device VGA,xres=1440,yres=900 -nic none -serial file:/kept/windows.log -qmp unix:setup.qmp,server=on,wait=off &
    vm=$!
    for _ in $(seq 25); do
      sleep 1
      node /verify/qmp.mjs setup.qmp "[{\"execute\":\"send-key\",\"arguments\":{\"keys\":[{\"type\":\"qcode\",\"data\":\"ret\"}]}}]" 2> /dev/null || true
    done
    wait $vm
    grep -q meh-prepared /kept/windows.log
    qemu-img convert -O qcow2 /kept/windows.qcow2.new /kept/windows.qcow2.done
    mv /kept/windows.qcow2.done /kept/windows.qcow2
    mv /kept/windows.vars.new /kept/windows.vars
    rm /kept/windows.qcow2.new
  ' sh "$iso" || fail "couldn't make the Windows image. $kept/windows.log says why"
ls -lh "$kept/windows.qcow2"
