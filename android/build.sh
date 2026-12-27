#!/bin/sh
# Builds dist/Flint-VERSION-android.apk. Needs a JDK, the Android SDK with its NDK, and Rust:
#   ANDROID_HOME   the SDK, with platforms;android-36 and build-tools;36.0.0
#   ANDROID_NDK    the NDK. Without it, the newest one in the SDK is used
#   FLINT_KEYSTORE and FLINT_KEYSTORE_PASSWORD
#                  the key to sign with. Without them, a key is made that is only good for trying
#   FLINT_ABIS     only some processors, such as "x86_64"
set -eu
cd "$(dirname "$0")"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' ../Cargo.toml | head -1)
code=$(echo "$version" | awk -F. '{ print $1 * 10000 + $2 * 100 + $3 }')
tools="$ANDROID_HOME/build-tools/36.0.0"
platform="$ANDROID_HOME/platforms/android-36/android.jar"
ndk="${ANDROID_NDK:-$(ls -d "$ANDROID_HOME"/ndk/* | sort -V | tail -1)}"
clang=$(echo "$ndk"/toolchains/llvm/prebuilt/*/bin)
api=26
out=build
rm -rf "$out"
mkdir -p "$out/assets" "$out/classes" "$out/gen" "$out/dex" ../dist

for abi in ${FLINT_ABIS:-arm64-v8a armeabi-v7a x86_64}; do
    case $abi in
        arm64-v8a) target=aarch64-linux-android cc=$target ;;
        armeabi-v7a) target=armv7-linux-androideabi cc=armv7a-linux-androideabi ;;
        x86_64) target=x86_64-linux-android cc=$target ;;
    esac
    name=$(echo "$target" | tr a-z- A-Z_)
    # Newer phones have larger pages of memory.
    env "CARGO_TARGET_${name}_LINKER=$clang/$cc$api-clang" \
        "CARGO_TARGET_${name}_RUSTFLAGS=-Clink-arg=-Wl,-z,max-page-size=16384" \
        cargo build --release --locked --manifest-path core/Cargo.toml --target "$target"
    install -D "core/target/$target/release/libflint.so" "$out/lib/$abi/libflint.so"
done

cp ../assets/fonts/Inter.ttf ../assets/fonts/Inter-Italic.ttf ../assets/fonts/Inter-OFL.txt "$out/assets"
"$tools/aapt2" compile --dir res -o "$out/res.zip"
"$tools/aapt2" link -o "$out/flint.apk" -I "$platform" --manifest AndroidManifest.xml \
    --min-sdk-version $api --target-sdk-version 36 --version-name "$version" \
    --version-code "$code" -A "$out/assets" -0 .ttf --java "$out/gen" "$out/res.zip"
# Only what every JDK knows: newer ones warn about more, such as loading a library at all.
javac -Xlint:cast,deprecation,fallthrough,overrides,rawtypes,static,try,unchecked,-options -Werror -encoding UTF-8 -source 17 -target 17 \
    -classpath "$platform" -d "$out/classes" $(find java "$out/gen" -name '*.java')
"$tools/d8" --release --min-api $api --lib "$platform" --output "$out/dex" \
    $(find "$out/classes" -name '*.class')
jar --update --file "$out/flint.apk" -C "$out/dex" classes.dex
# Libraries are used right out of the package, which only works if they are not compressed.
jar --update --no-compress --file "$out/flint.apk" -C "$out" lib
"$tools/zipalign" -f -P 16 4 "$out/flint.apk" "$out/aligned.apk"

if [ -z "${FLINT_KEYSTORE:-}" ]; then
    FLINT_KEYSTORE=$HOME/.android/debug.keystore FLINT_KEYSTORE_PASSWORD=android
    if [ ! -f "$FLINT_KEYSTORE" ]; then
        mkdir -p "$HOME/.android"
        keytool -genkeypair -keystore "$FLINT_KEYSTORE" -storepass android -alias flint \
            -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug"
    fi
fi
export FLINT_KEYSTORE_PASSWORD
apk="../dist/Flint-$version-android.apk"
"$tools/apksigner" sign --ks "$FLINT_KEYSTORE" --ks-pass env:FLINT_KEYSTORE_PASSWORD \
    --out "$apk" "$out/aligned.apk"
rm -f "$apk.idsig"
"$tools/apksigner" verify --min-sdk-version $api "$apk"
"$tools/zipalign" -c -P 16 4 "$apk"
echo "Built dist/Flint-$version-android.apk"
