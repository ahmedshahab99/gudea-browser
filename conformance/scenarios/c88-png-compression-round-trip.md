# C88 — PNG compression round trip

Scenario kind: png

Oracle: the real PNG encoders and decoder in `gudea-renderer`.
`encode_png_compressed` uses the approved pure-Rust `flate2` backend at a fixed
level; `encode_png_stored` writes std-only stored DEFLATE. Both streams are
fed to the real `decode_image`, and every RGBA byte is compared with the source
`Canvas` pixel buffer. A wrong expected value is a hard failure.

Table notation:
* `png-roundtrip`: `w;h;pattern` → `compressed=<ok|mismatch>;stored=<ok|mismatch>;pxsum=<n>`.
* `png-compression`: `w;h;pattern` → both streams decode and the DEFLATE stream
  is strictly smaller than the stored stream for a repetitive image.
* Patterns: `solid` (one opaque color) and `checker` (two colors, one with alpha).

| Section | Property |
|---|---|
| round-trip | both encoders reproduce every pixel exactly |
| compression | real DEFLATE shrinks a repetitive image; both decode |

### round-trip
Expected result table:
```text
# name :: mode :: input :: expected
solid-small :: png-roundtrip :: 4;4;solid :: compressed=ok;stored=ok;pxsum=9680
checker-small :: png-roundtrip :: 4;4;checker :: compressed=ok;stored=ok;pxsum=7640
solid-large :: png-roundtrip :: 32;32;solid :: compressed=ok;stored=ok;pxsum=619520
checker-large :: png-roundtrip :: 64;64;checker :: compressed=ok;stored=ok;pxsum=1955840
```
Oracle: the `pxsum` is the wrapping byte sum of the source RGBA buffer, so an
expected value can only match if the decoder returned the exact pixels.
Status: Design complete — machine verified against gudea-renderer

### compression
Expected result table:
```text
# name :: mode :: input :: expected
solid-small :: png-compression :: 4;4;solid :: compressed_decode=ok;stored_decode=ok;compressed_smaller=true
solid-large :: png-compression :: 32;32;solid :: compressed_decode=ok;stored_decode=ok;compressed_smaller=true
checker-large :: png-compression :: 64;64;checker :: compressed_decode=ok;stored_decode=ok;compressed_smaller=true
```
Oracle: a fixed compression level keeps output byte-stable; comparison is a
boolean (not a version-specific byte count) so the oracle stays honest across
library patch versions.
Status: Design complete — machine verified against gudea-renderer
