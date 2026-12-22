MEH_RELEASE_KEYS=${MEH_RELEASE_KEYS:-$(tr '\n' ' ' < scripts/release-keys.txt)}
MEH_NIGHTLY_KEYS=${MEH_NIGHTLY_KEYS-$(tr '\n' ' ' < scripts/nightly-keys.txt)}
export MEH_RELEASE_KEYS MEH_NIGHTLY_KEYS
