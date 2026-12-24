# What Mimir is built from

Written by `ci/third-party.sh` from `Cargo.lock` and from the manifest of
every package; not edited by hand. `ci/check.sh` fails when it no longer
fits, and when a licence is taken that `ci/licences-allowed.txt` does not
name. The program shows this list on its settings page and prints it with
`mimir --third-party`.

- **Licence** is what the package's own manifest says.
- **Taken** is the licence Mimir uses the package under where the manifest
  gives a choice: the first one of `ci/licences-allowed.txt` that is offered.
- `Cargo.lock` covers every platform and feature. A package for another
  system is never fetched on a Linux machine and is in no program built
  there; where no machine has read its manifest yet the line says
  "not fetched".
- The licence texts themselves: `ci/third-party.sh --texts`.

| Crate | Version | Licence | Taken | Note |
| --- | --- | --- | --- | --- |
| accesskit | 0.24.1 | MIT OR Apache-2.0 | MIT |  |
| accesskit_atspi_common | 0.19.1 | MIT OR Apache-2.0 | MIT |  |
| accesskit_consumer | 0.38.0 | MIT OR Apache-2.0 | MIT |  |
| accesskit_macos | 0.26.3 | not fetched | not fetched |  |
| accesskit_unix | 0.22.1 | MIT OR Apache-2.0 | MIT |  |
| accesskit_windows | 0.34.0 | not fetched | not fetched |  |
| addr2line | 0.27.1 | Apache-2.0 OR MIT | MIT |  |
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | MIT |  |
| aead | 0.6.1 | MIT OR Apache-2.0 | MIT |  |
| aes | 0.9.4 | MIT OR Apache-2.0 | MIT |  |
| ahash | 0.8.17 | MIT OR Apache-2.0 | MIT |  |
| aho-corasick | 1.1.5 | Unlicense OR MIT | MIT |  |
| alacritty_terminal | 0.26.0 | Apache-2.0 | Apache-2.0 |  |
| aligned | 0.4.3 | MIT OR Apache-2.0 | MIT |  |
| aligned-vec | 0.6.4 | MIT | MIT |  |
| alloca | 0.4.0 | MIT | MIT |  |
| allocator-api2 | 0.2.22 | MIT OR Apache-2.0 | MIT |  |
| android_system_properties | 0.1.6 | not fetched | not fetched |  |
| anes | 0.1.6 | MIT OR Apache-2.0 | MIT |  |
| annotate-snippets | 0.12.18 | MIT OR Apache-2.0 | MIT |  |
| anstyle | 1.0.15 | MIT OR Apache-2.0 | MIT |  |
| anyhow | 1.0.105 | MIT OR Apache-2.0 | MIT |  |
| arbitrary | 1.5.0 | MIT OR Apache-2.0 | MIT |  |
| arc-swap | 1.9.5 | MIT OR Apache-2.0 | MIT |  |
| arg_enum_proc_macro | 0.3.4 | MIT | MIT |  |
| argon2 | 0.6.0 | MIT OR Apache-2.0 | MIT |  |
| arraydeque | 0.5.1 | MIT/Apache-2.0 | MIT |  |
| arrayref | 0.3.9 | BSD-2-Clause | BSD-2-Clause |  |
| arrayvec | 0.7.9 | MIT OR Apache-2.0 | MIT |  |
| as-raw-xcb-connection | 1.0.1 | MIT OR Apache-2.0 | MIT |  |
| as-slice | 0.2.1 | MIT OR Apache-2.0 | MIT |  |
| ash | 0.38.0+1.3.281 | MIT OR Apache-2.0 | MIT |  |
| ashpd | 0.13.13 | MIT | MIT |  |
| ashpd | 0.14.3 | MIT | MIT |  |
| asn1-rs | 0.7.2 | MIT OR Apache-2.0 | MIT |  |
| asn1-rs-derive | 0.6.0 | MIT OR Apache-2.0 | MIT |  |
| asn1-rs-impl | 0.2.0 | MIT/Apache-2.0 | MIT |  |
| async-broadcast | 0.7.2 | MIT OR Apache-2.0 | MIT |  |
| async-channel | 2.5.0 | Apache-2.0 OR MIT | MIT |  |
| async-executor | 1.14.1 | Apache-2.0 OR MIT | MIT |  |
| async-fs | 2.3.0 | Apache-2.0 OR MIT | MIT |  |
| async-io | 2.7.0 | Apache-2.0 OR MIT | MIT |  |
| async-lock | 3.5.0 | Apache-2.0 OR MIT | MIT |  |
| async-net | 2.0.0 | Apache-2.0 OR MIT | MIT |  |
| async-process | 2.6.0 | Apache-2.0 OR MIT | MIT |  |
| async-recursion | 1.2.0 | MIT OR Apache-2.0 | MIT |  |
| async-signal | 0.2.15 | Apache-2.0 OR MIT | MIT |  |
| async-task | 4.8.0 | Apache-2.0 OR MIT | MIT |  |
| async-trait | 0.1.92 | MIT OR Apache-2.0 | MIT |  |
| atomic | 0.5.3 | Apache-2.0/MIT | MIT |  |
| atomic-waker | 1.1.2 | Apache-2.0 OR MIT | MIT |  |
| atspi | 0.29.0 | Apache-2.0 OR MIT | MIT |  |
| atspi-common | 0.13.0 | Apache-2.0 OR MIT | MIT |  |
| atspi-proxies | 0.13.0 | Apache-2.0 OR MIT | MIT |  |
| autocfg | 1.5.2 | Apache-2.0 OR MIT | MIT |  |
| av-scenechange | 0.14.1 | MIT | MIT |  |
| av1-grain | 0.2.5 | BSD-2-Clause | BSD-2-Clause |  |
| avif-serialize | 0.8.9 | BSD-3-Clause | BSD-3-Clause |  |
| backtrace | 0.3.77 | MIT OR Apache-2.0 | MIT |  |
| base62 | 2.2.6 | MIT | MIT |  |
| base64 | 0.22.1 | MIT OR Apache-2.0 | MIT |  |
| base64 | 0.23.1 | MIT OR Apache-2.0 | MIT |  |
| base64ct | 1.8.3 | Apache-2.0 OR MIT | MIT |  |
| bit-set | 0.11.1 | Apache-2.0 OR MIT | MIT |  |
| bit-vec | 0.10.2 | Apache-2.0 OR MIT | MIT |  |
| bit_field | 0.10.4 | MIT OR Apache-2.0 | MIT |  |
| bitflags | 1.3.2 | MIT/Apache-2.0 | MIT |  |
| bitflags | 2.13.2 | MIT OR Apache-2.0 | MIT |  |
| bitstream-io | 4.10.0 | MIT/Apache-2.0 | MIT |  |
| blake2 | 0.11.0 | MIT OR Apache-2.0 | MIT |  |
| block-buffer | 0.12.3 | MIT OR Apache-2.0 | MIT |  |
| block-padding | 0.4.2 | MIT OR Apache-2.0 | MIT |  |
| block2 | 0.5.1 | not fetched | not fetched |  |
| block2 | 0.6.2 | not fetched | not fetched |  |
| blocking | 1.7.0 | Apache-2.0 OR MIT | MIT |  |
| borsh | 1.9.0 | MIT OR Apache-2.0 | MIT |  |
| borsh-derive | 1.9.0 | Apache-2.0 | Apache-2.0 |  |
| bstr | 1.14.0 | MIT OR Apache-2.0 | MIT |  |
| built | 0.8.1 | MIT | MIT |  |
| bumpalo | 3.20.4 | MIT OR Apache-2.0 | MIT |  |
| bytemuck | 1.25.2 | Zlib OR Apache-2.0 OR MIT | MIT |  |
| bytemuck_derive | 1.12.1 | Zlib OR Apache-2.0 OR MIT | MIT |  |
| byteorder | 1.5.1 | Unlicense OR MIT | MIT |  |
| byteorder-lite | 0.1.0 | Unlicense OR MIT | MIT |  |
| bytes | 1.12.2 | MIT | MIT |  |
| c-enum | 0.2.3 | MIT OR Apache-2.0 | MIT |  |
| calloop | 0.14.5 | MIT | MIT |  |
| calloop-wayland-source | 0.4.2 | MIT | MIT |  |
| cast | 0.3.0 | MIT OR Apache-2.0 | MIT |  |
| cbc | 0.2.1 | MIT OR Apache-2.0 | MIT |  |
| cbindgen | 0.28.0 | not fetched | not fetched |  |
| cc | 1.15.0 | MIT OR Apache-2.0 | MIT |  |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | MIT |  |
| cfg_aliases | 0.2.2 | MIT | MIT |  |
| chacha20 | 0.10.2 | MIT OR Apache-2.0 | MIT |  |
| chacha20poly1305 | 0.11.0 | Apache-2.0 OR MIT | MIT |  |
| ciborium | 0.2.2 | Apache-2.0 | Apache-2.0 |  |
| ciborium-io | 0.2.2 | Apache-2.0 | Apache-2.0 |  |
| ciborium-ll | 0.2.2 | Apache-2.0 | Apache-2.0 |  |
| cipher | 0.5.2 | MIT OR Apache-2.0 | MIT |  |
| clap | 4.6.10 | MIT OR Apache-2.0 | MIT |  |
| clap_builder | 4.6.10 | MIT OR Apache-2.0 | MIT |  |
| clap_lex | 1.1.2 | MIT OR Apache-2.0 | MIT |  |
| cmov | 0.5.4 | Apache-2.0 OR MIT | MIT |  |
| codespan-reporting | 0.13.1 | Apache-2.0 | Apache-2.0 |  |
| color_quant | 1.1.0 | MIT | MIT |  |
| concurrent-queue | 2.5.0 | Apache-2.0 OR MIT | MIT |  |
| console_error_panic_hook | 0.1.7 | not fetched | not fetched |  |
| const-oid | 0.10.3 | Apache-2.0 OR MIT | MIT |  |
| const-random | 0.1.20 | MIT OR Apache-2.0 | MIT |  |
| const-random-macro | 0.1.18 | MIT OR Apache-2.0 | MIT |  |
| convert_case | 0.10.0 | MIT | MIT |  |
| convert_case | 0.11.0 | MIT | MIT |  |
| core-foundation | 0.10.1 | MIT OR Apache-2.0 | MIT |  |
| core-foundation-sys | 0.8.7 | MIT OR Apache-2.0 | MIT |  |
| core-graphics | 0.24.0 | not fetched | not fetched |  |
| core-graphics-types | 0.2.0 | not fetched | not fetched |  |
| core-text | 21.0.0 | not fetched | not fetched |  |
| core_detect | 1.0.0 | MIT/Apache-2.0 | MIT |  |
| core_maths | 0.1.1 | MIT | MIT |  |
| cosmic-text | 0.19.0 | MIT OR Apache-2.0 | MIT |  |
| cpubits | 0.1.1 | MIT OR Apache-2.0 | MIT |  |
| cpufeatures | 0.3.2 | MIT OR Apache-2.0 | MIT |  |
| crc32fast | 1.5.6 | MIT OR Apache-2.0 | MIT |  |
| criterion | 0.8.2 | Apache-2.0 OR MIT | MIT |  |
| criterion-plot | 0.8.2 | Apache-2.0 OR MIT | MIT |  |
| crossbeam-deque | 0.8.8 | MIT OR Apache-2.0 | MIT |  |
| crossbeam-epoch | 0.9.21 | MIT OR Apache-2.0 | MIT |  |
| crossbeam-queue | 0.3.14 | MIT OR Apache-2.0 | MIT |  |
| crossbeam-utils | 0.8.23 | MIT OR Apache-2.0 | MIT |  |
| crunchy | 0.2.4 | MIT | MIT |  |
| crypto-common | 0.2.2 | MIT OR Apache-2.0 | MIT |  |
| ctap-hid-fido2 | 3.6.1 | MIT | MIT |  |
| ctor | 1.0.15 | not fetched | not fetched |  |
| ctutils | 0.4.9 | Apache-2.0 OR MIT | MIT |  |
| cursor-icon | 1.2.0 | MIT OR Apache-2.0 OR Zlib | MIT |  |
| curve25519-dalek | 5.1.0 | BSD-3-Clause | BSD-3-Clause |  |
| curve25519-dalek-derive | 0.1.1 | MIT/Apache-2.0 | MIT |  |
| data-encoding | 2.11.1 | MIT | MIT |  |
| data-url | 0.3.2 | MIT OR Apache-2.0 | MIT |  |
| der-parser | 10.0.0 | MIT OR Apache-2.0 | MIT |  |
| deranged | 0.5.9 | MIT OR Apache-2.0 | MIT |  |
| derive_more | 2.1.1 | MIT | MIT |  |
| derive_more-impl | 2.1.1 | MIT | MIT |  |
| digest | 0.11.3 | MIT OR Apache-2.0 | MIT |  |
| dirs | 6.0.0 | MIT OR Apache-2.0 | MIT |  |
| dirs-sys | 0.5.0 | MIT OR Apache-2.0 | MIT |  |
| dispatch2 | 0.3.1 | not fetched | not fetched |  |
| displaydoc | 0.2.7 | MIT OR Apache-2.0 | MIT |  |
| dlib | 0.5.3 | MIT | MIT |  |
| document-features | 0.2.12 | MIT OR Apache-2.0 | MIT |  |
| downcast-rs | 1.2.1 | MIT/Apache-2.0 | MIT |  |
| dunce | 1.0.5 | CC0-1.0 OR MIT-0 OR Apache-2.0 | Apache-2.0 |  |
| dwrote | 0.11.5 | not fetched | not fetched |  |
| dyn-clone | 1.0.20 | MIT OR Apache-2.0 | MIT |  |
| ed25519 | 3.0.0 | Apache-2.0 OR MIT | MIT |  |
| ed25519-dalek | 3.0.0 | BSD-3-Clause | BSD-3-Clause |  |
| either | 1.19.0 | MIT OR Apache-2.0 | MIT |  |
| embed-resource | 3.0.12 | MIT | MIT |  |
| encoding_rs | 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause | (Apache-2.0 OR MIT) AND BSD-3-Clause |  |
| encoding_rs_io | 0.1.8 | MIT OR Apache-2.0 | MIT |  |
| endi | 1.1.1 | MIT | MIT |  |
| enumflags2 | 0.7.12 | MIT OR Apache-2.0 | MIT |  |
| enumflags2_derive | 0.7.12 | MIT OR Apache-2.0 | MIT |  |
| enumn | 0.1.14 | MIT OR Apache-2.0 | MIT |  |
| equator | 0.4.2 | MIT | MIT |  |
| equator-macro | 0.4.2 | MIT | MIT |  |
| equivalent | 1.0.3 | Apache-2.0 OR MIT | MIT |  |
| errno | 0.3.15 | MIT OR Apache-2.0 | MIT |  |
| etagere | 0.2.15 | MIT/Apache-2.0 | MIT |  |
| euclid | 0.22.14 | MIT OR Apache-2.0 | MIT |  |
| event-listener | 5.4.2 | Apache-2.0 OR MIT | MIT |  |
| event-listener-strategy | 0.5.4 | Apache-2.0 OR MIT | MIT |  |
| exr | 1.74.3 | BSD-3-Clause | BSD-3-Clause |  |
| fastrand | 2.5.0 | Apache-2.0 OR MIT | MIT |  |
| fax | 0.2.7 | MIT | MIT |  |
| fdeflate | 0.3.7 | MIT OR Apache-2.0 | MIT |  |
| fiat-crypto | 0.3.0 | not fetched | not fetched |  |
| filedescriptor | 0.8.3 | MIT | MIT |  |
| find-msvc-tools | 0.1.18 | MIT OR Apache-2.0 | MIT |  |
| fixedbitset | 0.5.9 | MIT OR Apache-2.0 | MIT |  |
| flate2 | 1.1.11 | MIT OR Apache-2.0 | MIT |  |
| float-cmp | 0.9.0 | MIT | MIT |  |
| float-ord | 0.3.2 | MIT / Apache-2.0 | MIT |  |
| flume | 0.12.0 | Apache-2.0/MIT | MIT |  |
| fnv | 1.0.7 | Apache-2.0 / MIT | MIT |  |
| foldhash | 0.2.0 | Zlib | Zlib |  |
| font-types | 0.11.3 | MIT OR Apache-2.0 | MIT |  |
| font-types | 0.12.7 | MIT OR Apache-2.0 | MIT |  |
| fontconfig-parser | 0.5.9 | MIT | MIT |  |
| fontdb | 0.23.0 | MIT | MIT |  |
| fontdb | 0.24.0 | MIT | MIT |  |
| foreign-types | 0.5.0 | not fetched | not fetched |  |
| foreign-types-macros | 0.2.4 | not fetched | not fetched |  |
| foreign-types-shared | 0.3.1 | not fetched | not fetched |  |
| form_urlencoded | 1.2.3 | MIT OR Apache-2.0 | MIT |  |
| freetype-sys | 0.20.1 | MIT | MIT |  |
| futures | 0.3.34 | MIT OR Apache-2.0 | MIT |  |
| futures-channel | 0.3.34 | MIT OR Apache-2.0 | MIT |  |
| futures-concurrency | 7.7.1 | MIT OR Apache-2.0 | MIT |  |
| futures-core | 0.3.34 | MIT OR Apache-2.0 | MIT |  |
| futures-executor | 0.3.34 | MIT OR Apache-2.0 | MIT |  |
| futures-io | 0.3.34 | MIT OR Apache-2.0 | MIT |  |
| futures-lite | 2.7.0 | Apache-2.0 OR MIT | MIT |  |
| futures-macro | 0.3.34 | MIT OR Apache-2.0 | MIT |  |
| futures-sink | 0.3.34 | MIT OR Apache-2.0 | MIT |  |
| futures-task | 0.3.34 | MIT OR Apache-2.0 | MIT |  |
| futures-util | 0.3.34 | MIT OR Apache-2.0 | MIT |  |
| gethostname | 1.1.0 | Apache-2.0 | Apache-2.0 |  |
| getrandom | 0.2.17 | MIT OR Apache-2.0 | MIT |  |
| getrandom | 0.3.4 | MIT OR Apache-2.0 | MIT |  |
| getrandom | 0.4.4 | MIT OR Apache-2.0 | MIT |  |
| gif | 0.14.2 | MIT OR Apache-2.0 | MIT |  |
| gimli | 0.34.1 | MIT OR Apache-2.0 | MIT |  |
| gl_generator | 0.14.0 | not fetched | not fetched |  |
| glob | 0.3.4 | MIT OR Apache-2.0 | MIT |  |
| globset | 0.4.22 | Unlicense OR MIT | MIT |  |
| globwalk | 0.8.1 | MIT | MIT |  |
| glow | 0.18.0 | MIT OR Apache-2.0 OR Zlib | MIT |  |
| glutin_wgl_sys | 0.6.1 | not fetched | not fetched |  |
| gpu-allocator | 0.28.0 | MIT OR Apache-2.0 | MIT |  |
| gpui | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| gpui-macros | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| gpui_bench_metrics | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| gpui_derive_refineable | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| gpui_http_client | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| gpui_platform | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| gpui_platform_apple | 0.3.0 | not fetched | not fetched |  |
| gpui_platform_ios | 0.3.0 | not fetched | not fetched |  |
| gpui_platform_linux | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| gpui_platform_macos | 0.3.0 | not fetched | not fetched |  |
| gpui_platform_web | 0.3.0 | not fetched | not fetched |  |
| gpui_platform_windows | 0.3.0 | not fetched | not fetched |  |
| gpui_refineable | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| gpui_renderer_d3d11 | 0.3.0 | not fetched | not fetched |  |
| gpui_renderer_wgpu | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| gpui_scheduler | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| gpui_shared_string | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| gpui_sum_tree | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| gpui_util | 0.3.0 | Apache-2.0 | Apache-2.0 |  |
| granit-parser | 1.3.0 | MIT OR Apache-2.0 | MIT |  |
| half | 2.7.1 | MIT OR Apache-2.0 | MIT |  |
| harfrust | 0.5.2 | MIT | MIT |  |
| harfrust | 0.12.0 | MIT | MIT |  |
| hash32 | 0.3.1 | MIT OR Apache-2.0 | MIT |  |
| hashbrown | 0.14.5 | MIT OR Apache-2.0 | MIT |  |
| hashbrown | 0.16.1 | MIT OR Apache-2.0 | MIT |  |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 | MIT |  |
| heapless | 0.9.4 | MIT OR Apache-2.0 | MIT |  |
| heck | 0.4.1 | not fetched | not fetched |  |
| heck | 0.5.0 | MIT OR Apache-2.0 | MIT |  |
| hermit-abi | 0.5.3 | MIT OR Apache-2.0 | MIT |  |
| hex | 0.4.3 | MIT OR Apache-2.0 | MIT |  |
| hidapi | 2.6.7 | MIT | MIT | owner to confirm: carries the C code of HIDAPI, with a licence file of its own (etc/hidapi) |
| hkdf | 0.13.0 | MIT OR Apache-2.0 | MIT |  |
| hmac | 0.13.0 | MIT OR Apache-2.0 | MIT |  |
| home | 0.5.12 | MIT OR Apache-2.0 | MIT |  |
| http | 1.6.0 | MIT OR Apache-2.0 | MIT |  |
| http-body | 1.1.0 | MIT | MIT |  |
| hybrid-array | 0.4.16 | MIT OR Apache-2.0 | MIT |  |
| icu_collections | 2.4.0 | Unicode-3.0 | Unicode-3.0 |  |
| icu_locale_core | 2.4.0 | Unicode-3.0 | Unicode-3.0 |  |
| icu_locale_fallback | 2.4.0 | Unicode-3.0 | Unicode-3.0 |  |
| icu_locale_fallback_data | 2.4.0 | Unicode-3.0 | Unicode-3.0 |  |
| icu_normalizer | 2.4.0 | Unicode-3.0 | Unicode-3.0 |  |
| icu_normalizer_data | 2.4.0 | Unicode-3.0 | Unicode-3.0 |  |
| icu_properties | 2.4.0 | Unicode-3.0 | Unicode-3.0 |  |
| icu_properties_data | 2.4.0 | Unicode-3.0 | Unicode-3.0 |  |
| icu_provider | 2.4.0 | Unicode-3.0 | Unicode-3.0 |  |
| icu_segmenter | 2.4.0 | Unicode-3.0 | Unicode-3.0 |  |
| icu_segmenter_data | 2.4.0 | Unicode-3.0 | Unicode-3.0 |  |
| idna | 1.1.0 | MIT OR Apache-2.0 | MIT |  |
| idna_adapter | 1.2.2 | Apache-2.0 OR MIT | MIT |  |
| ignore | 0.4.35 | Unlicense OR MIT | MIT |  |
| image | 0.25.10 | MIT OR Apache-2.0 | MIT |  |
| image-webp | 0.2.5 | MIT OR Apache-2.0 | MIT |  |
| imagesize | 0.15.0 | MIT | MIT |  |
| imgref | 1.12.3 | CC0-1.0 OR Apache-2.0 | Apache-2.0 |  |
| indexmap | 2.15.0 | Apache-2.0 OR MIT | MIT |  |
| inout | 0.2.6 | MIT OR Apache-2.0 | MIT |  |
| interpolate_name | 0.2.4 | MIT | MIT |  |
| inventory | 0.3.27 | MIT OR Apache-2.0 | MIT |  |
| is-docker | 0.2.0 | MIT | MIT |  |
| is-wsl | 0.4.0 | MIT | MIT |  |
| itertools | 0.11.0 | MIT OR Apache-2.0 | MIT |  |
| itertools | 0.13.0 | MIT OR Apache-2.0 | MIT |  |
| itertools | 0.14.0 | MIT OR Apache-2.0 | MIT |  |
| itoa | 1.0.19 | MIT OR Apache-2.0 | MIT |  |
| jiff | 0.2.46 | Unlicense OR MIT | MIT |  |
| jiff-core | 0.1.8 | Unlicense OR MIT | MIT |  |
| jiff-static | 0.2.46 | Unlicense OR MIT | MIT |  |
| jiff-tzdb | 0.1.10 | Unlicense OR MIT | MIT |  |
| jiff-tzdb-platform | 0.1.3 | Unlicense OR MIT | MIT |  |
| jni-sys | 0.3.1 | not fetched | not fetched |  |
| jni-sys | 0.4.1 | not fetched | not fetched |  |
| jni-sys-macros | 0.4.1 | not fetched | not fetched |  |
| jobserver | 0.1.36 | MIT OR Apache-2.0 | MIT |  |
| js-sys | 0.3.107 | MIT OR Apache-2.0 | MIT |  |
| khronos-egl | 6.0.0 | MIT/Apache-2.0 | MIT |  |
| khronos_api | 3.1.0 | not fetched | not fetched |  |
| kurbo | 0.13.2 | Apache-2.0 OR MIT | MIT |  |
| lazy_static | 1.5.1 | MIT OR Apache-2.0 | MIT |  |
| lebe | 0.5.3 | BSD-3-Clause | BSD-3-Clause |  |
| libc | 0.2.191 | MIT OR Apache-2.0 | MIT |  |
| libfuzzer-sys | 0.4.13 | (MIT OR Apache-2.0) AND NCSA | (MIT OR Apache-2.0) AND NCSA |  |
| libloading | 0.8.9 | ISC | ISC |  |
| libm | 0.2.16 | MIT | MIT |  |
| libredox | 0.1.25 | MIT | MIT |  |
| linebender_resource_handle | 0.1.1 | Apache-2.0 OR MIT | MIT |  |
| link-section | 0.19.5 | not fetched | not fetched |  |
| linktime-proc-macro | 0.2.3 | not fetched | not fetched |  |
| linux-raw-sys | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | MIT |  |
| litemap | 0.8.3 | Unicode-3.0 | Unicode-3.0 |  |
| litrs | 1.1.0 | MIT OR Apache-2.0 | MIT |  |
| lock_api | 0.4.14 | MIT OR Apache-2.0 | MIT |  |
| log | 0.4.35 | MIT OR Apache-2.0 | MIT |  |
| loop9 | 0.1.5 | MIT | MIT |  |
| lyon_geom | 1.0.20 | MIT OR Apache-2.0 | MIT |  |
| lyon_path | 1.0.19 | MIT OR Apache-2.0 | MIT |  |
| mac-notification-sys | 0.6.16 | not fetched | not fetched |  |
| mach2 | 0.6.0 | not fetched | not fetched |  |
| macro_rules_attribute | 0.2.3 | Apache-2.0 OR MIT OR Zlib | MIT |  |
| macro_rules_attribute-proc_macro | 0.2.3 | Apache-2.0 OR MIT OR Zlib | MIT |  |
| maybe-rayon | 0.1.1 | MIT | MIT |  |
| md-5 | 0.11.0 | MIT OR Apache-2.0 | MIT |  |
| memchr | 2.8.4 | Unlicense OR MIT | MIT |  |
| memmap2 | 0.9.12 | MIT OR Apache-2.0 | MIT |  |
| memoffset | 0.9.1 | MIT | MIT |  |
| minimal-lexical | 0.2.1 | MIT/Apache-2.0 | MIT |  |
| miniz_oxide | 0.8.9 | MIT OR Zlib OR Apache-2.0 | MIT |  |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 | MIT |  |
| mio | 1.2.6 | MIT | MIT |  |
| miow | 0.6.1 | MIT OR Apache-2.0 | MIT |  |
| moxcms | 0.8.2 | BSD-3-Clause OR Apache-2.0 | Apache-2.0 |  |
| multiversion | 0.8.1 | MIT OR Apache-2.0 | MIT |  |
| multiversion-macros | 0.8.1 | MIT OR Apache-2.0 | MIT |  |
| multiversion_no_op | 1.0.0 | Apache-2.0 OR MIT | MIT |  |
| naga | 31.0.1 | MIT OR Apache-2.0 | MIT |  |
| naga-types | 31.0.1 | MIT OR Apache-2.0 | MIT |  |
| ndk-sys | 0.6.0+11769913 | not fetched | not fetched |  |
| new_debug_unreachable | 1.0.6 | MIT | MIT |  |
| no_std_io2 | 0.9.4 | Apache-2.0 OR MIT | MIT |  |
| nohash-hasher | 0.2.0 | Apache-2.0 OR MIT | MIT |  |
| nom | 7.1.3 | MIT | MIT |  |
| nom | 8.0.0 | MIT | MIT |  |
| noop_proc_macro | 0.3.0 | MIT | MIT |  |
| normpath | 1.5.2 | MIT OR Apache-2.0 | MIT |  |
| notify-rust | 4.19.0 | MIT OR Apache-2.0 | MIT |  |
| ntapi | 0.4.3 | Apache-2.0 OR MIT | MIT |  |
| num | 0.4.3 | MIT OR Apache-2.0 | MIT |  |
| num-bigint | 0.4.8 | MIT OR Apache-2.0 | MIT |  |
| num-bigint-dig | 0.9.1 | MIT/Apache-2.0 | MIT |  |
| num-complex | 0.4.6 | MIT OR Apache-2.0 | MIT |  |
| num-conv | 0.2.2 | MIT OR Apache-2.0 | MIT |  |
| num-derive | 0.4.2 | MIT OR Apache-2.0 | MIT |  |
| num-integer | 0.1.47 | MIT OR Apache-2.0 | MIT |  |
| num-iter | 0.1.46 | MIT OR Apache-2.0 | MIT |  |
| num-rational | 0.4.2 | MIT OR Apache-2.0 | MIT |  |
| num-traits | 0.2.19 | MIT OR Apache-2.0 | MIT |  |
| num_cpus | 1.17.0 | MIT OR Apache-2.0 | MIT |  |
| objc-sys | 0.3.5 | not fetched | not fetched |  |
| objc2 | 0.5.3 | not fetched | not fetched |  |
| objc2 | 0.6.5 | not fetched | not fetched |  |
| objc2-app-kit | 0.2.2 | not fetched | not fetched |  |
| objc2-app-kit | 0.3.2 | not fetched | not fetched |  |
| objc2-core-data | 0.2.2 | not fetched | not fetched |  |
| objc2-core-foundation | 0.3.2 | Zlib OR Apache-2.0 OR MIT | MIT |  |
| objc2-core-graphics | 0.3.2 | not fetched | not fetched |  |
| objc2-core-image | 0.2.2 | not fetched | not fetched |  |
| objc2-core-text | 0.3.2 | not fetched | not fetched |  |
| objc2-core-video | 0.3.2 | Zlib OR Apache-2.0 OR MIT | MIT |  |
| objc2-encode | 4.1.0 | not fetched | not fetched |  |
| objc2-foundation | 0.2.2 | not fetched | not fetched |  |
| objc2-foundation | 0.3.2 | not fetched | not fetched |  |
| objc2-io-surface | 0.3.2 | not fetched | not fetched |  |
| objc2-metal | 0.2.2 | not fetched | not fetched |  |
| objc2-metal | 0.3.2 | not fetched | not fetched |  |
| objc2-quartz-core | 0.2.2 | not fetched | not fetched |  |
| objc2-quartz-core | 0.3.2 | not fetched | not fetched |  |
| objc2-security | 0.3.2 | not fetched | not fetched |  |
| objc2-ui-kit | 0.3.2 | not fetched | not fetched |  |
| objc2-uniform-type-identifiers | 0.3.2 | not fetched | not fetched |  |
| objc2-user-notifications | 0.3.2 | not fetched | not fetched |  |
| object | 0.40.0 | Apache-2.0 OR MIT | MIT |  |
| oid-registry | 0.8.1 | MIT OR Apache-2.0 | MIT |  |
| once_cell | 1.21.4 | MIT OR Apache-2.0 | MIT |  |
| oo7 | 0.7.3 | MIT | MIT |  |
| oorandom | 11.1.5 | MIT | MIT |  |
| open | 5.4.5 | MIT | MIT |  |
| option-ext | 0.2.0 | MPL-2.0 | MPL-2.0 | owner to confirm: MPL-2.0 (file-level copyleft) in the program |
| ordered-float | 5.5.1 | MIT | MIT |  |
| ordered-stream | 0.2.0 | MIT OR Apache-2.0 | MIT |  |
| pad | 0.1.6 | MIT | MIT |  |
| page_size | 0.6.0 | MIT/Apache-2.0 | MIT |  |
| parking | 2.2.1 | Apache-2.0 OR MIT | MIT |  |
| parking_lot | 0.12.5 | MIT OR Apache-2.0 | MIT |  |
| parking_lot_core | 0.9.12 | MIT OR Apache-2.0 | MIT |  |
| password-hash | 0.6.1 | MIT OR Apache-2.0 | MIT |  |
| paste | 1.0.15 | MIT OR Apache-2.0 | MIT |  |
| pastey | 0.1.1 | MIT OR Apache-2.0 | MIT |  |
| pastey | 0.2.3 | MIT OR Apache-2.0 | MIT |  |
| pathfinder_geometry | 0.5.1 | MIT/Apache-2.0 | MIT |  |
| pathfinder_simd | 0.5.7 | MIT OR Apache-2.0 | MIT |  |
| pbkdf2 | 0.13.0 | MIT OR Apache-2.0 | MIT |  |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 | MIT |  |
| perf-event-data | 0.1.8 | MIT OR Apache-2.0 | MIT |  |
| perf-event-open-sys2 | 5.0.6 | MIT OR Apache-2.0 | MIT |  |
| perf-event2 | 0.7.4 | MIT OR Apache-2.0 | MIT |  |
| phc | 0.6.1 | Apache-2.0 OR MIT | MIT |  |
| phf | 0.13.1 | MIT | MIT |  |
| phf_generator | 0.13.1 | MIT | MIT |  |
| phf_macros | 0.13.1 | MIT | MIT |  |
| phf_shared | 0.13.1 | MIT | MIT |  |
| pico-args | 0.5.0 | MIT | MIT |  |
| pin-project | 1.2.0 | Apache-2.0 OR MIT | MIT |  |
| pin-project-internal | 1.2.0 | Apache-2.0 OR MIT | MIT |  |
| pin-project-lite | 0.2.19 | Apache-2.0 OR MIT | MIT |  |
| piper | 0.2.5 | MIT OR Apache-2.0 | MIT |  |
| pkg-config | 0.3.34 | MIT OR Apache-2.0 | MIT |  |
| plotters | 0.3.7 | MIT | MIT |  |
| plotters-backend | 0.3.7 | MIT | MIT |  |
| plotters-svg | 0.3.7 | MIT | MIT |  |
| png | 0.18.1 | MIT OR Apache-2.0 | MIT |  |
| polling | 3.12.0 | Apache-2.0 OR MIT | MIT |  |
| pollster | 0.2.5 | Apache-2.0/MIT | MIT |  |
| pollster | 0.4.0 | Apache-2.0/MIT | MIT |  |
| poly1305 | 0.9.1 | Apache-2.0 OR MIT | MIT |  |
| polycool | 0.4.0 | MIT OR Apache-2.0 | MIT |  |
| portable-atomic | 1.15.0 | Apache-2.0 OR MIT | MIT |  |
| portable-atomic-util | 0.2.8 | Apache-2.0 OR MIT | MIT |  |
| postage | 0.5.0 | MIT | MIT |  |
| potential_utf | 0.1.6 | Unicode-3.0 | Unicode-3.0 |  |
| powerfmt | 0.2.1 | MIT OR Apache-2.0 | MIT |  |
| ppv-lite86 | 0.2.21 | MIT OR Apache-2.0 | MIT |  |
| presser | 0.3.1 | MIT OR Apache-2.0 | MIT |  |
| proc-macro-crate | 3.5.0 | MIT OR Apache-2.0 | MIT |  |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | MIT |  |
| profiling | 1.0.18 | MIT OR Apache-2.0 | MIT |  |
| profiling-procmacros | 1.0.18 | MIT OR Apache-2.0 | MIT |  |
| proptest | 1.12.0 | MIT OR Apache-2.0 | MIT |  |
| proptest-macro | 0.6.0 | MIT OR Apache-2.0 | MIT |  |
| pty-process | 0.5.4 | MIT | MIT |  |
| pulldown-cmark | 0.13.6 | MIT | MIT |  |
| pxfm | 0.2.2 | BSD-3-Clause OR Apache-2.0 | Apache-2.0 |  |
| qoi | 0.4.1 | MIT/Apache-2.0 | MIT |  |
| quick-error | 1.2.3 | MIT/Apache-2.0 | MIT |  |
| quick-error | 2.0.1 | MIT/Apache-2.0 | MIT |  |
| quick-xml | 0.41.0 | MIT | MIT |  |
| quote | 1.0.47 | MIT OR Apache-2.0 | MIT |  |
| r-efi | 5.3.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | MIT | owner to confirm: MIT of the choice |
| r-efi | 7.2.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | MIT | owner to confirm: MIT of the choice |
| rand | 0.8.8 | MIT OR Apache-2.0 | MIT |  |
| rand | 0.9.5 | MIT OR Apache-2.0 | MIT |  |
| rand | 0.10.5 | MIT OR Apache-2.0 | MIT |  |
| rand_chacha | 0.3.1 | MIT OR Apache-2.0 | MIT |  |
| rand_chacha | 0.9.0 | MIT OR Apache-2.0 | MIT |  |
| rand_core | 0.6.4 | MIT OR Apache-2.0 | MIT |  |
| rand_core | 0.9.5 | MIT OR Apache-2.0 | MIT |  |
| rand_core | 0.10.1 | MIT OR Apache-2.0 | MIT |  |
| rand_xorshift | 0.5.0 | MIT OR Apache-2.0 | MIT |  |
| range-alloc | 0.1.5 | not fetched | not fetched |  |
| rangemap | 1.10.0 | MIT/Apache-2.0 | MIT |  |
| rav1e | 0.8.1 | BSD-2-Clause | BSD-2-Clause |  |
| ravif | 0.13.0 | BSD-3-Clause | BSD-3-Clause |  |
| raw-window-handle | 0.6.2 | MIT OR Apache-2.0 OR Zlib | MIT |  |
| raw-window-metal | 1.1.0 | not fetched | not fetched |  |
| rayon | 1.12.0 | MIT OR Apache-2.0 | MIT |  |
| rayon-core | 1.13.0 | MIT OR Apache-2.0 | MIT |  |
| read-fonts | 0.37.0 | MIT OR Apache-2.0 | MIT |  |
| read-fonts | 0.41.0 | MIT OR Apache-2.0 | MIT |  |
| redox_syscall | 0.5.18 | MIT | MIT |  |
| redox_users | 0.5.3 | not fetched | not fetched |  |
| ref-cast | 1.0.27 | MIT OR Apache-2.0 | MIT |  |
| ref-cast-impl | 1.0.27 | MIT OR Apache-2.0 | MIT |  |
| regex | 1.13.2 | MIT OR Apache-2.0 | MIT |  |
| regex-automata | 0.4.19 | MIT OR Apache-2.0 | MIT |  |
| regex-syntax | 0.8.12 | MIT OR Apache-2.0 | MIT |  |
| renderdoc-sys | 1.1.0 | MIT OR Apache-2.0 | MIT |  |
| resvg | 0.49.0 | Apache-2.0 OR MIT | MIT |  |
| rgb | 0.8.53 | MIT | MIT |  |
| ring | 0.17.14 | Apache-2.0 AND ISC | Apache-2.0 AND ISC |  |
| roxmltree | 0.21.3 | MIT OR Apache-2.0 | MIT |  |
| rust-i18n | 4.2.4 | MIT | MIT |  |
| rust-i18n-macro | 4.2.4 | MIT | MIT |  |
| rust-i18n-support | 4.2.4 | MIT | MIT |  |
| rustc-demangle | 0.1.28 | MIT/Apache-2.0 | MIT |  |
| rustc-hash | 1.1.0 | Apache-2.0/MIT | MIT |  |
| rustc-hash | 2.1.5 | Apache-2.0 OR MIT | MIT |  |
| rustc_version | 0.4.1 | MIT OR Apache-2.0 | MIT |  |
| rusticata-macros | 4.1.0 | MIT/Apache-2.0 | MIT |  |
| rustix | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | MIT |  |
| rustix-openpty | 0.2.0 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | MIT |  |
| rustversion | 1.0.23 | MIT OR Apache-2.0 | MIT |  |
| rusty-fork | 0.3.1 | MIT/Apache-2.0 | MIT |  |
| ryu | 1.0.23 | Apache-2.0 OR BSL-1.0 | Apache-2.0 |  |
| same-file | 1.0.6 | Unlicense/MIT | MIT |  |
| schemars | 1.2.3 | MIT | MIT |  |
| schemars_derive | 1.2.3 | MIT | MIT |  |
| scoped-tls | 1.0.1 | MIT/Apache-2.0 | MIT |  |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 | MIT |  |
| seahash | 4.1.0 | MIT | MIT |  |
| self_cell | 1.3.0 | Apache-2.0 OR GPL-2.0-only | Apache-2.0 | owner to confirm: Apache-2.0 of the choice |
| semver | 1.0.28 | MIT OR Apache-2.0 | MIT |  |
| serde | 1.0.230 | MIT OR Apache-2.0 | MIT |  |
| serde-saphyr | 1.3.0 | MIT OR Apache-2.0 | MIT |  |
| serde_bytes | 0.11.19 | MIT OR Apache-2.0 | MIT |  |
| serde_core | 1.0.230 | MIT OR Apache-2.0 | MIT |  |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 | MIT |  |
| serde_derive_internals | 0.30.0 | MIT OR Apache-2.0 | MIT |  |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | MIT |  |
| serde_repr | 0.1.21 | MIT OR Apache-2.0 | MIT |  |
| serde_spanned | 0.6.9 | MIT OR Apache-2.0 | MIT |  |
| serde_spanned | 1.1.3 | MIT OR Apache-2.0 | MIT |  |
| serde_urlencoded | 0.7.1 | MIT/Apache-2.0 | MIT |  |
| sha1_smol | 1.0.1 | BSD-3-Clause | BSD-3-Clause |  |
| sha2 | 0.11.3 | MIT OR Apache-2.0 | MIT |  |
| shlex | 2.0.1 | MIT OR Apache-2.0 | MIT |  |
| signal-hook | 0.4.6 | MIT OR Apache-2.0 | MIT |  |
| signal-hook-registry | 1.4.9 | MIT OR Apache-2.0 | MIT |  |
| signature | 3.0.0 | Apache-2.0 OR MIT | MIT |  |
| simd-adler32 | 0.3.10 | MIT | MIT |  |
| simd_helpers | 0.1.1 | MIT | MIT |  |
| simdutf8 | 0.1.5 | MIT OR Apache-2.0 | MIT |  |
| simplecss | 0.2.2 | Apache-2.0 OR MIT | MIT |  |
| siphasher | 1.0.5 | MIT OR Apache-2.0 | MIT |  |
| skrifa | 0.40.0 | MIT OR Apache-2.0 | MIT |  |
| skrifa | 0.44.0 | MIT OR Apache-2.0 | MIT |  |
| slab | 0.4.12 | MIT | MIT |  |
| slotmap | 1.1.1 | Zlib | Zlib |  |
| smallvec | 1.16.6 | MIT OR Apache-2.0 | MIT |  |
| smol | 2.0.2 | Apache-2.0 OR MIT | MIT |  |
| smol_str | 0.3.7 | MIT OR Apache-2.0 | MIT |  |
| socket2 | 0.6.7 | MIT OR Apache-2.0 | MIT |  |
| spin | 0.9.9 | MIT | MIT |  |
| spin | 0.10.1 | MIT | MIT |  |
| spirv | 0.4.0+sdk-1.4.341.0 | Apache-2.0 | Apache-2.0 |  |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 | MIT |  |
| static_assertions | 1.1.0 | MIT OR Apache-2.0 | MIT |  |
| strict-num | 0.1.1 | MIT | MIT |  |
| strum | 0.28.0 | MIT | MIT |  |
| strum_macros | 0.28.0 | MIT | MIT |  |
| subtle | 2.6.1 | BSD-3-Clause | BSD-3-Clause |  |
| svg_fmt | 0.4.5 | MIT/Apache-2.0 | MIT |  |
| svgtypes | 0.16.2 | Apache-2.0 OR MIT | MIT |  |
| swash | 0.2.11 | Apache-2.0 OR MIT | MIT |  |
| syn | 2.0.119 | MIT OR Apache-2.0 | MIT |  |
| syn | 3.0.10 | MIT OR Apache-2.0 | MIT |  |
| synstructure | 0.13.2 | MIT | MIT |  |
| synstructure | 0.14.0 | MIT | MIT |  |
| sys-locale | 0.3.2 | MIT OR Apache-2.0 | MIT |  |
| sysinfo | 0.31.4 | MIT | MIT |  |
| taffy | 0.16.1 | MIT | MIT |  |
| target-features | 0.1.6 | MIT OR Apache-2.0 | MIT |  |
| tauri-winrt-notification | 0.8.1 | not fetched | not fetched |  |
| tempfile | 3.27.0 | MIT OR Apache-2.0 | MIT |  |
| termcolor | 1.4.1 | Unlicense OR MIT | MIT |  |
| thiserror | 1.0.69 | MIT OR Apache-2.0 | MIT |  |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | MIT |  |
| thiserror-impl | 1.0.69 | MIT OR Apache-2.0 | MIT |  |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 | MIT |  |
| tiff | 0.11.3 | MIT | MIT |  |
| time | 0.3.55 | MIT OR Apache-2.0 | MIT |  |
| time-core | 0.1.9 | MIT OR Apache-2.0 | MIT |  |
| time-macros | 0.2.32 | MIT OR Apache-2.0 | MIT |  |
| tiny-keccak | 2.0.2 | CC0-1.0 | CC0-1.0 |  |
| tiny-skia | 0.12.0 | BSD-3-Clause | BSD-3-Clause |  |
| tiny-skia-path | 0.12.0 | BSD-3-Clause | BSD-3-Clause |  |
| tinystr | 0.8.5 | Unicode-3.0 | Unicode-3.0 |  |
| tinytemplate | 1.2.1 | Apache-2.0 OR MIT | MIT |  |
| tinyvec | 1.13.3 | Zlib OR Apache-2.0 OR MIT | MIT |  |
| tokio | 1.54.2 | MIT | MIT |  |
| tokio-macros | 2.7.2 | MIT | MIT |  |
| toml | 0.8.23 | MIT OR Apache-2.0 | MIT |  |
| toml | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 | MIT |  |
| toml_datetime | 0.6.11 | MIT OR Apache-2.0 | MIT |  |
| toml_datetime | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 | MIT |  |
| toml_edit | 0.22.27 | MIT OR Apache-2.0 | MIT |  |
| toml_edit | 0.25.22+spec-1.1.0 | MIT OR Apache-2.0 | MIT |  |
| toml_parser | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 | MIT |  |
| toml_write | 0.1.2 | MIT OR Apache-2.0 | MIT |  |
| toml_writer | 1.2.0+spec-1.1.0 | MIT OR Apache-2.0 | MIT |  |
| tracing | 0.1.45 | MIT | MIT |  |
| tracing-attributes | 0.1.32 | MIT | MIT |  |
| tracing-core | 0.1.37 | MIT | MIT |  |
| triomphe | 0.1.17 | MIT OR Apache-2.0 | MIT |  |
| ttf-parser | 0.25.1 | MIT OR Apache-2.0 | MIT |  |
| typenum | 1.20.1 | MIT OR Apache-2.0 | MIT |  |
| uds_windows | 1.2.1 | not fetched | not fetched |  |
| unarray | 0.1.4 | MIT OR Apache-2.0 | MIT |  |
| unicase | 2.10.0 | MIT OR Apache-2.0 | MIT |  |
| unicode-bidi | 0.3.18 | MIT OR Apache-2.0 | MIT |  |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | (MIT OR Apache-2.0) AND Unicode-3.0 |  |
| unicode-linebreak | 0.1.5 | Apache-2.0 | Apache-2.0 |  |
| unicode-properties | 0.1.3 | not fetched | not fetched |  |
| unicode-script | 0.5.9 | MIT OR Apache-2.0 | MIT |  |
| unicode-segmentation | 1.14.0 | MIT OR Apache-2.0 | MIT |  |
| unicode-vo | 0.1.0 | MIT/Apache-2.0 | MIT |  |
| unicode-width | 0.1.14 | MIT OR Apache-2.0 | MIT |  |
| unicode-width | 0.2.3 | MIT OR Apache-2.0 | MIT |  |
| universal-hash | 0.6.1 | MIT OR Apache-2.0 | MIT |  |
| untrusted | 0.9.0 | ISC | ISC |  |
| url | 2.5.9 | MIT OR Apache-2.0 | MIT |  |
| usvg | 0.49.0 | Apache-2.0 OR MIT | MIT |  |
| utf8_iter | 1.1.0 | Apache-2.0 OR MIT | MIT |  |
| utf_types | 1.0.0 | Apache-2.0 OR MIT | MIT |  |
| uuid | 1.29.3 | Apache-2.0 OR MIT | MIT |  |
| v_frame | 0.3.9 | BSD-2-Clause | BSD-2-Clause |  |
| version_check | 0.9.5 | MIT/Apache-2.0 | MIT |  |
| vswhom | 0.1.0 | MIT | MIT |  |
| vswhom-sys | 0.1.3 | MIT | MIT |  |
| vte | 0.15.0 | Apache-2.0 OR MIT | MIT |  |
| wait-timeout | 0.2.1 | MIT/Apache-2.0 | MIT |  |
| waker-fn | 1.2.0 | Apache-2.0 OR MIT | MIT |  |
| walkdir | 2.5.1 | Unlicense/MIT | MIT |  |
| wasi | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | MIT |  |
| wasip2 | 1.0.4+wasi-0.2.12 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | MIT |  |
| wasm-bindgen | 0.2.130 | MIT OR Apache-2.0 | MIT |  |
| wasm-bindgen-futures | 0.4.80 | MIT OR Apache-2.0 | MIT |  |
| wasm-bindgen-macro | 0.2.130 | MIT OR Apache-2.0 | MIT |  |
| wasm-bindgen-macro-support | 0.2.130 | MIT OR Apache-2.0 | MIT |  |
| wasm-bindgen-shared | 0.2.130 | MIT OR Apache-2.0 | MIT |  |
| wasm_thread | 0.3.3 | not fetched | not fetched |  |
| wayland-backend | 0.3.17 | MIT | MIT |  |
| wayland-client | 0.31.15 | MIT | MIT |  |
| wayland-cursor | 0.31.14 | MIT | MIT |  |
| wayland-protocols | 0.32.13 | MIT | MIT |  |
| wayland-protocols-plasma | 0.3.12 | MIT | MIT |  |
| wayland-protocols-wlr | 0.3.12 | MIT | MIT |  |
| wayland-scanner | 0.31.11 | MIT | MIT |  |
| wayland-sys | 0.31.11 | MIT | MIT |  |
| web-sys | 0.3.107 | MIT OR Apache-2.0 | MIT |  |
| web-time | 1.1.0 | MIT OR Apache-2.0 | MIT |  |
| weezl | 0.1.12 | MIT OR Apache-2.0 | MIT |  |
| wgpu | 31.0.1 | MIT OR Apache-2.0 | MIT |  |
| wgpu-core | 31.0.1 | MIT OR Apache-2.0 | MIT |  |
| wgpu-core-deps-apple | 31.0.1 | not fetched | not fetched |  |
| wgpu-core-deps-emscripten | 31.0.1 | not fetched | not fetched |  |
| wgpu-core-deps-linux-android-bsd | 31.0.1 | MIT OR Apache-2.0 | MIT |  |
| wgpu-core-deps-wasm | 31.0.1 | not fetched | not fetched |  |
| wgpu-core-deps-windows | 31.0.1 | not fetched | not fetched |  |
| wgpu-hal | 31.0.1 | MIT OR Apache-2.0 | MIT |  |
| wgpu-naga-bridge | 31.0.1 | MIT OR Apache-2.0 | MIT |  |
| wgpu-sync | 31.0.1 | MIT OR Apache-2.0 | MIT |  |
| wgpu-types | 31.0.1 | MIT OR Apache-2.0 | MIT |  |
| which | 8.0.7 | MIT | MIT |  |
| winapi | 0.3.9 | MIT/Apache-2.0 | MIT |  |
| winapi-i686-pc-windows-gnu | 0.4.0 | MIT/Apache-2.0 | MIT |  |
| winapi-util | 0.1.11 | Unlicense OR MIT | MIT |  |
| winapi-x86_64-pc-windows-gnu | 0.4.0 | MIT/Apache-2.0 | MIT |  |
| windows | 0.57.0 | MIT OR Apache-2.0 | MIT |  |
| windows | 0.61.3 | MIT OR Apache-2.0 | MIT |  |
| windows | 0.62.2 | MIT OR Apache-2.0 | MIT |  |
| windows-capture | 1.5.0 | MIT | MIT |  |
| windows-collections | 0.2.0 | MIT OR Apache-2.0 | MIT |  |
| windows-collections | 0.3.2 | MIT OR Apache-2.0 | MIT |  |
| windows-core | 0.57.0 | MIT OR Apache-2.0 | MIT |  |
| windows-core | 0.61.2 | MIT OR Apache-2.0 | MIT |  |
| windows-core | 0.62.2 | MIT OR Apache-2.0 | MIT |  |
| windows-future | 0.2.1 | MIT OR Apache-2.0 | MIT |  |
| windows-future | 0.3.2 | MIT OR Apache-2.0 | MIT |  |
| windows-implement | 0.57.0 | MIT OR Apache-2.0 | MIT |  |
| windows-implement | 0.60.2 | MIT OR Apache-2.0 | MIT |  |
| windows-interface | 0.57.0 | MIT OR Apache-2.0 | MIT |  |
| windows-interface | 0.59.3 | MIT OR Apache-2.0 | MIT |  |
| windows-link | 0.1.3 | MIT OR Apache-2.0 | MIT |  |
| windows-link | 0.2.1 | MIT OR Apache-2.0 | MIT |  |
| windows-link | 0.101.0 | MIT OR Apache-2.0 | MIT |  |
| windows-numerics | 0.2.0 | MIT OR Apache-2.0 | MIT |  |
| windows-numerics | 0.3.1 | MIT OR Apache-2.0 | MIT |  |
| windows-registry | 0.6.1 | not fetched | not fetched |  |
| windows-result | 0.1.2 | MIT OR Apache-2.0 | MIT |  |
| windows-result | 0.3.4 | MIT OR Apache-2.0 | MIT |  |
| windows-result | 0.4.1 | MIT OR Apache-2.0 | MIT |  |
| windows-strings | 0.4.2 | MIT OR Apache-2.0 | MIT |  |
| windows-strings | 0.5.1 | MIT OR Apache-2.0 | MIT |  |
| windows-sys | 0.52.0 | MIT OR Apache-2.0 | MIT |  |
| windows-sys | 0.59.0 | MIT OR Apache-2.0 | MIT |  |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 | MIT |  |
| windows-sys | 0.101.0 | MIT OR Apache-2.0 | MIT |  |
| windows-targets | 0.52.6 | MIT OR Apache-2.0 | MIT |  |
| windows-threading | 0.1.0 | MIT OR Apache-2.0 | MIT |  |
| windows-threading | 0.2.1 | MIT OR Apache-2.0 | MIT |  |
| windows-version | 0.1.7 | not fetched | not fetched |  |
| windows_aarch64_gnullvm | 0.52.6 | MIT OR Apache-2.0 | MIT |  |
| windows_aarch64_msvc | 0.52.6 | MIT OR Apache-2.0 | MIT |  |
| windows_i686_gnu | 0.52.6 | MIT OR Apache-2.0 | MIT |  |
| windows_i686_gnullvm | 0.52.6 | MIT OR Apache-2.0 | MIT |  |
| windows_i686_msvc | 0.52.6 | MIT OR Apache-2.0 | MIT |  |
| windows_x86_64_gnu | 0.52.6 | MIT OR Apache-2.0 | MIT |  |
| windows_x86_64_gnullvm | 0.52.6 | MIT OR Apache-2.0 | MIT |  |
| windows_x86_64_msvc | 0.52.6 | MIT OR Apache-2.0 | MIT |  |
| winnow | 0.7.15 | MIT | MIT |  |
| winnow | 1.0.5 | MIT | MIT |  |
| winreg | 0.56.0 | MIT | MIT |  |
| wio | 0.2.2 | not fetched | not fetched |  |
| wit-bindgen | 0.57.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | MIT |  |
| writeable | 0.6.4 | Unicode-3.0 | Unicode-3.0 |  |
| x11 | 2.21.0 | MIT | MIT |  |
| x11rb | 0.13.2 | MIT OR Apache-2.0 | MIT |  |
| x11rb-protocol | 0.13.2 | MIT OR Apache-2.0 | MIT |  |
| x509-parser | 0.18.1 | MIT OR Apache-2.0 | MIT |  |
| xcb | 1.7.1 | MIT | MIT |  |
| xcursor | 0.3.12 | MIT | MIT |  |
| xkbcommon | 0.8.0 | MIT | MIT |  |
| xkeysym | 0.2.1 | MIT OR Apache-2.0 OR Zlib | MIT |  |
| xml-rs | 0.8.29 | not fetched | not fetched |  |
| xmlwriter | 0.1.0 | MIT | MIT |  |
| y4m | 0.8.0 | MIT | MIT |  |
| yazi | 0.2.2 | Apache-2.0 OR MIT | MIT |  |
| yeslogic-fontconfig-sys | 6.0.2 | MIT | MIT |  |
| yoke | 0.8.4 | Unicode-3.0 | Unicode-3.0 |  |
| yoke-derive | 0.8.4 | Unicode-3.0 | Unicode-3.0 |  |
| zbus | 5.19.0 | MIT | MIT |  |
| zbus | 6.7.0 | MIT | MIT |  |
| zbus-lockstep | 0.5.2 | MIT | MIT |  |
| zbus-lockstep-macros | 0.5.2 | MIT | MIT |  |
| zbus_macros | 5.19.0 | MIT | MIT |  |
| zbus_macros | 6.7.0 | MIT | MIT |  |
| zbus_names | 4.3.5 | MIT | MIT |  |
| zbus_utils | 6.2.0 | MIT | MIT |  |
| zbus_xml | 5.2.1 | MIT | MIT |  |
| zcheapstr | 1.4.0 | MIT | MIT |  |
| zed-font-kit | 0.3.0 | MIT OR Apache-2.0 | MIT |  |
| zed-scap | 0.3.0 | MIT | MIT |  |
| zed-xim | 0.3.0 | MIT | MIT |  |
| zed-xim-ctext | 0.3.0 | MIT | MIT |  |
| zed-xim-parser | 0.3.0 | MIT | MIT |  |
| zeno | 0.3.3 | Apache-2.0 OR MIT | MIT |  |
| zerocopy | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | MIT |  |
| zerocopy-derive | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | MIT |  |
| zerofrom | 0.1.8 | Unicode-3.0 | Unicode-3.0 |  |
| zerofrom-derive | 0.1.8 | Unicode-3.0 | Unicode-3.0 |  |
| zeroize | 1.9.2 | Apache-2.0 OR MIT | MIT |  |
| zeroize_derive | 1.5.0 | Apache-2.0 OR MIT | MIT |  |
| zerotrie | 0.2.5 | Unicode-3.0 | Unicode-3.0 |  |
| zerovec | 0.11.9 | Unicode-3.0 | Unicode-3.0 |  |
| zerovec-derive | 0.11.7 | Unicode-3.0 | Unicode-3.0 |  |
| zgvariant | 2.0.0 | MIT | MIT |  |
| zgvariant_derive | 2.0.0 | MIT | MIT |  |
| zlib-rs | 0.6.10 | Zlib | Zlib |  |
| zmij | 1.0.23 | MIT | MIT |  |
| zocket | 0.2.1 | MIT | MIT |  |
| zruntime | 0.2.5 | MIT | MIT |  |
| zune-core | 0.5.5 | MIT OR Apache-2.0 OR Zlib | MIT |  |
| zune-inflate | 0.2.55 | MIT OR Apache-2.0 OR Zlib | MIT |  |
| zune-jpeg | 0.5.17 | MIT OR Apache-2.0 OR Zlib | MIT |  |
| zvariant | 5.15.1 | MIT | MIT |  |
| zvariant_derive | 5.15.1 | MIT | MIT |  |
| zvariant_utils | 4.2.0 | MIT | MIT |  |

## Counted by the licence that is taken

- MIT: 603
- not fetched: 71
- Apache-2.0: 28
- Unicode-3.0: 22
- BSD-3-Clause: 10
- BSD-2-Clause: 4
- Zlib: 3
- ISC: 2
- (Apache-2.0 OR MIT) AND BSD-3-Clause: 1
- (MIT OR Apache-2.0) AND NCSA: 1
- (MIT OR Apache-2.0) AND Unicode-3.0: 1
- Apache-2.0 AND ISC: 1
- CC0-1.0: 1
- MPL-2.0: 1
