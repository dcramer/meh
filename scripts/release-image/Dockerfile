ARG UBUNTU
FROM ubuntu:${UBUNTU}
ENV DEBIAN_FRONTEND=noninteractive RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo HOME=/tmp
ENV PATH=/opt/cargo/bin:/opt/node/bin:/usr/local/bin:/usr/bin:/bin
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl git sudo xz-utils
WORKDIR /setup
COPY . .
RUN node=v$(cat .node-version) && \
  file=node-$node-linux-$(dpkg --print-architecture | sed s/amd64/x64/).tar.xz && \
  curl -fsSLO "https://nodejs.org/dist/$node/$file" && \
  curl -fsSL "https://nodejs.org/dist/$node/SHASUMS256.txt" | grep " $file\$" | sha256sum -c && \
  mkdir /opt/node && tar -xJf "$file" -C /opt/node --strip-components=1
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --no-modify-path --default-toolchain none --profile minimal && \
  scripts/bootstrap.sh --build && mkdir -p /opt/cargo/registry && chmod -R a+rwX /opt /tmp
