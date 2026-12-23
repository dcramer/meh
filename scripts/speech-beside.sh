#!/bin/sh

set -eu
mkdir -p "$1/speech"
ln -sfn ../meh-speech "$1/speech/meh-speech"
