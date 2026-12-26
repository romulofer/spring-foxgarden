#!/bin/sh
# Makes project-settings.jar anew from ProjectSettings.java: `build.sh <Maven's folder> [output]`.
set -e
here=$(cd "$(dirname "$0")" && pwd)
out=${2:-$here/project-settings.jar}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/META-INF/plexus"
cp "$here/components.xml" "$work/META-INF/plexus/"
javac --release 8 -Xlint:-options -g:none -cp "$1/lib/*" -d "$work" "$here/ProjectSettings.java"
jar --create --no-manifest --date=2025-01-01T00:00:00Z --file "$out" -C "$work" META-INF/plexus/components.xml -C "$work" foxgarden/ProjectSettings.class
