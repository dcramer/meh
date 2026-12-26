FROM ubuntu:24.04 AS inspect
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
  binutils 7zip nodejs

FROM inspect
ARG VERIFY_UID=1000
RUN id "$VERIFY_UID" || useradd -u "$VERIFY_UID" verify
RUN DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
  ca-certificates cloud-image-utils curl openssh-client openssl ovmf qemu-system-x86 qemu-utils swtpm
