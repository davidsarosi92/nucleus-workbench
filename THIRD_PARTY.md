# Third-party material

nucleus workbench's own code is under AGPL-3.0-only ([LICENSE](LICENSE)).
What came from elsewhere:

- **The marks** of PostgreSQL, MySQL, MariaDB, SQLite, DuckDB, ClickHouse
  and Trino in
  `app/assets/logos` are from [Simple Icons](https://simpleicons.org)
  (CC0-1.0). They are their owners' trademarks and only tell which database
  a connection leads to. nucleus's mark is from
  [nucleus](https://github.com/davidsarosi92/nucleus).
- **The letters of a PDF report** in `app/assets/fonts` are
  [Noto Sans and Noto Sans Mono](https://github.com/notofonts/latin-greek-cyrillic),
  under the SIL Open Font License 1.1 (`app/assets/fonts/OFL.txt`).
- **The world of the map**, `app/assets/world.bin`, is made from
  [Natural Earth](https://www.naturalearthdata.com) (public domain). Streets
  are asked for from OpenStreetMap when the user wants them:
  © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright), ODbL.
- **nucleus**, the database and its client, is compiled in: the same
  holder's work, AGPL-3.0-only and MIT, with third-party material of its
  own ([list](https://github.com/davidsarosi92/nucleus/blob/main/THIRD_PARTY.md)).
- **JDBC drivers** are not part of the app: the user adds them, from files or
  downloaded from [Maven Central](https://central.sonatype.com) when asked
  for, under their makers' licences, which are shown before the download.
- **Java** is not part of the app either: where there is none, it is downloaded
  when asked for, from [Eclipse Temurin](https://adoptium.net)'s releases:
  OpenJDK, GPL-2.0 with the Classpath Exception, its notices in its `legal`
  folder. Drivers run in it as a process of their own.

## Compiled into the app

<!-- made by tools/third_party.py from here on -->

### Rust crates

| Crate | Version | Licence |
|---|---|---|
| [adler2](https://crates.io/crates/adler2) | 2.0.1 | 0BSD OR MIT OR Apache-2.0 |
| [aead](https://crates.io/crates/aead) | 0.6.1 | MIT OR Apache-2.0 |
| [aes](https://crates.io/crates/aes) | 0.9.4 | MIT OR Apache-2.0 |
| [aes-gcm](https://crates.io/crates/aes-gcm) | 0.11.1 | Apache-2.0 OR MIT |
| [ahash](https://crates.io/crates/ahash) | 0.8.17 | MIT OR Apache-2.0 |
| [aho-corasick](https://crates.io/crates/aho-corasick) | 1.1.5 | Unlicense OR MIT |
| [android_system_properties](https://crates.io/crates/android_system_properties) | 0.1.7 | MIT OR Apache-2.0 |
| [apple-native-keyring-store](https://crates.io/crates/apple-native-keyring-store) | 1.0.3 | MIT OR Apache-2.0 |
| [argon2](https://crates.io/crates/argon2) | 0.6.0 | MIT OR Apache-2.0 |
| [arrow-array](https://crates.io/crates/arrow-array) | 60.2.0 | Apache-2.0 AND MIT |
| [arrow-buffer](https://crates.io/crates/arrow-buffer) | 60.2.0 | Apache-2.0 |
| [arrow-cmp](https://crates.io/crates/arrow-cmp) | 60.2.0 | Apache-2.0 |
| [arrow-data](https://crates.io/crates/arrow-data) | 60.2.0 | Apache-2.0 |
| [arrow-ipc](https://crates.io/crates/arrow-ipc) | 60.2.0 | Apache-2.0 |
| [arrow-schema](https://crates.io/crates/arrow-schema) | 60.2.0 | Apache-2.0 |
| [arrow-select](https://crates.io/crates/arrow-select) | 60.2.0 | Apache-2.0 |
| [async-broadcast](https://crates.io/crates/async-broadcast) | 0.7.2 | MIT OR Apache-2.0 |
| [async-channel](https://crates.io/crates/async-channel) | 2.5.0 | Apache-2.0 OR MIT |
| [async-executor](https://crates.io/crates/async-executor) | 1.14.1 | Apache-2.0 OR MIT |
| [async-io](https://crates.io/crates/async-io) | 2.7.0 | Apache-2.0 OR MIT |
| [async-lock](https://crates.io/crates/async-lock) | 3.5.0 | Apache-2.0 OR MIT |
| [async-process](https://crates.io/crates/async-process) | 2.6.0 | Apache-2.0 OR MIT |
| [async-recursion](https://crates.io/crates/async-recursion) | 1.2.0 | MIT OR Apache-2.0 |
| [async-signal](https://crates.io/crates/async-signal) | 0.2.15 | Apache-2.0 OR MIT |
| [async-task](https://crates.io/crates/async-task) | 4.8.0 | Apache-2.0 OR MIT |
| [async-trait](https://crates.io/crates/async-trait) | 0.1.92 | MIT OR Apache-2.0 |
| [atoi_simd](https://crates.io/crates/atoi_simd) | 0.18.1 | MIT OR Apache-2.0 |
| [atomic-waker](https://crates.io/crates/atomic-waker) | 1.1.2 | Apache-2.0 OR MIT |
| [aws-lc-rs](https://crates.io/crates/aws-lc-rs) | 1.20.0 | ISC AND (Apache-2.0 OR ISC) |
| [aws-lc-sys](https://crates.io/crates/aws-lc-sys) | 0.48.0 | ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0) |
| [base16ct](https://crates.io/crates/base16ct) | 1.0.0 | Apache-2.0 OR MIT |
| [base64](https://crates.io/crates/base64) | 0.23.1 | MIT OR Apache-2.0 |
| [base64ct](https://crates.io/crates/base64ct) | 1.8.3 | Apache-2.0 OR MIT |
| [bcrypt-pbkdf](https://crates.io/crates/bcrypt-pbkdf) | 0.11.0 | MIT OR Apache-2.0 |
| [bitflags](https://crates.io/crates/bitflags) | 2.13.2 | MIT OR Apache-2.0 |
| [blake2](https://crates.io/crates/blake2) | 0.11.0 | MIT OR Apache-2.0 |
| [block-buffer](https://crates.io/crates/block-buffer) | 0.12.3 | MIT OR Apache-2.0 |
| [block-padding](https://crates.io/crates/block-padding) | 0.4.2 | MIT OR Apache-2.0 |
| [blocking](https://crates.io/crates/blocking) | 1.7.0 | Apache-2.0 OR MIT |
| [blowfish](https://crates.io/crates/blowfish) | 0.10.0 | MIT OR Apache-2.0 |
| [bumpalo](https://crates.io/crates/bumpalo) | 3.20.4 | MIT OR Apache-2.0 |
| [byteorder](https://crates.io/crates/byteorder) | 1.5.1 | Unlicense OR MIT |
| [bytes](https://crates.io/crates/bytes) | 1.12.2 | MIT |
| [calamine](https://crates.io/crates/calamine) | 0.40.0 | MIT |
| [cbc](https://crates.io/crates/cbc) | 0.2.1 | MIT OR Apache-2.0 |
| [cfb](https://crates.io/crates/cfb) | 0.17.0 | MIT |
| [cfg-if](https://crates.io/crates/cfg-if) | 1.0.5 | MIT OR Apache-2.0 |
| [chacha20](https://crates.io/crates/chacha20) | 0.10.2 | MIT OR Apache-2.0 |
| [chrono](https://crates.io/crates/chrono) | 0.4.46 | MIT OR Apache-2.0 |
| [cipher](https://crates.io/crates/cipher) | 0.5.3 | MIT OR Apache-2.0 |
| [cmov](https://crates.io/crates/cmov) | 0.5.4 | Apache-2.0 OR MIT |
| [codepage](https://crates.io/crates/codepage) | 0.1.3 | Apache-2.0 OR MIT |
| [concurrent-queue](https://crates.io/crates/concurrent-queue) | 2.5.0 | Apache-2.0 OR MIT |
| [const-oid](https://crates.io/crates/const-oid) | 0.10.3 | Apache-2.0 OR MIT |
| [const-random](https://crates.io/crates/const-random) | 0.1.20 | MIT OR Apache-2.0 |
| [const-random-macro](https://crates.io/crates/const-random-macro) | 0.1.18 | MIT OR Apache-2.0 |
| [constant_time_eq](https://crates.io/crates/constant_time_eq) | 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| [core-foundation](https://crates.io/crates/core-foundation) | 0.10.1 | MIT OR Apache-2.0 |
| [core-foundation-sys](https://crates.io/crates/core-foundation-sys) | 0.8.7 | MIT OR Apache-2.0 |
| [core_detect](https://crates.io/crates/core_detect) | 1.0.0 | MIT/Apache-2.0 |
| [cpubits](https://crates.io/crates/cpubits) | 0.1.1 | MIT OR Apache-2.0 |
| [cpufeatures](https://crates.io/crates/cpufeatures) | 0.3.2 | MIT OR Apache-2.0 |
| [crc32fast](https://crates.io/crates/crc32fast) | 1.5.6 | MIT OR Apache-2.0 |
| [crossbeam-utils](https://crates.io/crates/crossbeam-utils) | 0.8.23 | MIT OR Apache-2.0 |
| [crunchy](https://crates.io/crates/crunchy) | 0.2.4 | MIT |
| [crypto-bigint](https://crates.io/crates/crypto-bigint) | 0.7.12 | Apache-2.0 OR MIT |
| [crypto-common](https://crates.io/crates/crypto-common) | 0.2.2 | MIT OR Apache-2.0 |
| [crypto-primes](https://crates.io/crates/crypto-primes) | 0.7.2 | Apache-2.0 OR MIT |
| [ctr](https://crates.io/crates/ctr) | 0.10.1 | MIT OR Apache-2.0 |
| [ctutils](https://crates.io/crates/ctutils) | 0.4.9 | Apache-2.0 OR MIT |
| [curve25519-dalek](https://crates.io/crates/curve25519-dalek) | 5.1.0 | BSD-3-Clause |
| [curve25519-dalek-derive](https://crates.io/crates/curve25519-dalek-derive) | 0.1.1 | MIT/Apache-2.0 |
| [data-encoding](https://crates.io/crates/data-encoding) | 2.11.1 | MIT |
| [debug_unsafe](https://crates.io/crates/debug_unsafe) | 0.1.4 | MIT OR Apache-2.0 |
| [delegate](https://crates.io/crates/delegate) | 0.13.5 | MIT OR Apache-2.0 |
| [der](https://crates.io/crates/der) | 0.8.3 | Apache-2.0 OR MIT |
| [digest](https://crates.io/crates/digest) | 0.11.3 | MIT OR Apache-2.0 |
| [ecdsa](https://crates.io/crates/ecdsa) | 0.17.1 | Apache-2.0 OR MIT |
| [ed25519](https://crates.io/crates/ed25519) | 3.0.0 | Apache-2.0 OR MIT |
| [ed25519-dalek](https://crates.io/crates/ed25519-dalek) | 3.0.0 | BSD-3-Clause |
| [elliptic-curve](https://crates.io/crates/elliptic-curve) | 0.14.3 | Apache-2.0 OR MIT |
| [encoding_rs](https://crates.io/crates/encoding_rs) | 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause |
| [endi](https://crates.io/crates/endi) | 1.1.1 | MIT |
| [enum_dispatch](https://crates.io/crates/enum_dispatch) | 0.3.13 | MIT OR Apache-2.0 |
| [enumflags2](https://crates.io/crates/enumflags2) | 0.7.12 | MIT OR Apache-2.0 |
| [enumflags2_derive](https://crates.io/crates/enumflags2_derive) | 0.7.12 | MIT OR Apache-2.0 |
| [equivalent](https://crates.io/crates/equivalent) | 1.0.3 | Apache-2.0 OR MIT |
| [errno](https://crates.io/crates/errno) | 0.3.15 | MIT OR Apache-2.0 |
| [event-listener](https://crates.io/crates/event-listener) | 5.4.2 | Apache-2.0 OR MIT |
| [event-listener-strategy](https://crates.io/crates/event-listener-strategy) | 0.5.4 | Apache-2.0 OR MIT |
| [fast-float2](https://crates.io/crates/fast-float2) | 0.2.4 | MIT OR Apache-2.0 |
| [fastrand](https://crates.io/crates/fastrand) | 2.5.0 | Apache-2.0 OR MIT |
| [ff](https://crates.io/crates/ff) | 0.14.0 | MIT/Apache-2.0 |
| [fiat-crypto](https://crates.io/crates/fiat-crypto) | 0.3.0 | MIT OR Apache-2.0 OR BSD-1-Clause |
| [flatbuffers](https://crates.io/crates/flatbuffers) | 25.12.19 | Apache-2.0 |
| [flate2](https://crates.io/crates/flate2) | 1.1.11 | MIT OR Apache-2.0 |
| [fnv](https://crates.io/crates/fnv) | 1.0.7 | Apache-2.0 / MIT |
| [futures](https://crates.io/crates/futures) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-channel](https://crates.io/crates/futures-channel) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-core](https://crates.io/crates/futures-core) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-executor](https://crates.io/crates/futures-executor) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-io](https://crates.io/crates/futures-io) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-lite](https://crates.io/crates/futures-lite) | 2.7.0 | Apache-2.0 OR MIT |
| [futures-macro](https://crates.io/crates/futures-macro) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-sink](https://crates.io/crates/futures-sink) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-task](https://crates.io/crates/futures-task) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-util](https://crates.io/crates/futures-util) | 0.3.34 | MIT OR Apache-2.0 |
| [getrandom](https://crates.io/crates/getrandom) | 0.2.17 | MIT OR Apache-2.0 |
| [getrandom](https://crates.io/crates/getrandom) | 0.4.4 | MIT OR Apache-2.0 |
| [ghash](https://crates.io/crates/ghash) | 0.6.0 | Apache-2.0 OR MIT |
| [group](https://crates.io/crates/group) | 0.14.0 | MIT/Apache-2.0 |
| [half](https://crates.io/crates/half) | 2.7.1 | MIT OR Apache-2.0 |
| [hashbrown](https://crates.io/crates/hashbrown) | 0.17.2 | MIT OR Apache-2.0 |
| [hermit-abi](https://crates.io/crates/hermit-abi) | 0.5.3 | MIT OR Apache-2.0 |
| [hex](https://crates.io/crates/hex) | 0.4.3 | MIT OR Apache-2.0 |
| [hex-literal](https://crates.io/crates/hex-literal) | 1.1.0 | MIT OR Apache-2.0 |
| [hkdf](https://crates.io/crates/hkdf) | 0.13.0 | MIT OR Apache-2.0 |
| [hmac](https://crates.io/crates/hmac) | 0.13.0 | MIT OR Apache-2.0 |
| [http](https://crates.io/crates/http) | 1.6.0 | MIT OR Apache-2.0 |
| [httparse](https://crates.io/crates/httparse) | 1.10.1 | MIT OR Apache-2.0 |
| [hybrid-array](https://crates.io/crates/hybrid-array) | 0.4.16 | MIT OR Apache-2.0 |
| [iana-time-zone](https://crates.io/crates/iana-time-zone) | 0.1.65 | MIT OR Apache-2.0 |
| [iana-time-zone-haiku](https://crates.io/crates/iana-time-zone-haiku) | 0.1.2 | MIT OR Apache-2.0 |
| [indexmap](https://crates.io/crates/indexmap) | 2.15.0 | Apache-2.0 OR MIT |
| [inout](https://crates.io/crates/inout) | 0.2.6 | MIT OR Apache-2.0 |
| [itoa](https://crates.io/crates/itoa) | 1.0.19 | MIT OR Apache-2.0 |
| [jni](https://crates.io/crates/jni) | 0.22.5 | MIT OR Apache-2.0 |
| [jni-macros](https://crates.io/crates/jni-macros) | 0.22.5 | MIT OR Apache-2.0 |
| [jni-sys](https://crates.io/crates/jni-sys) | 0.4.1 | MIT OR Apache-2.0 |
| [jni-sys-macros](https://crates.io/crates/jni-sys-macros) | 0.4.1 | MIT OR Apache-2.0 |
| [js-sys](https://crates.io/crates/js-sys) | 0.3.107 | MIT OR Apache-2.0 |
| [keccak](https://crates.io/crates/keccak) | 0.2.4 | Apache-2.0 OR MIT |
| [kem](https://crates.io/crates/kem) | 0.3.0 | Apache-2.0 OR MIT |
| [keyring](https://crates.io/crates/keyring) | 4.2.0 | MIT OR Apache-2.0 |
| [keyring-core](https://crates.io/crates/keyring-core) | 1.1.0 | MIT OR Apache-2.0 |
| [libc](https://crates.io/crates/libc) | 0.2.192 | MIT OR Apache-2.0 |
| [libm](https://crates.io/crates/libm) | 0.2.16 | MIT |
| [linux-raw-sys](https://crates.io/crates/linux-raw-sys) | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| [log](https://crates.io/crates/log) | 0.4.35 | MIT OR Apache-2.0 |
| [md5](https://crates.io/crates/md5) | 0.8.1 | Apache-2.0 OR MIT |
| [memchr](https://crates.io/crates/memchr) | 2.8.4 | Unlicense OR MIT |
| [memoffset](https://crates.io/crates/memoffset) | 0.9.1 | MIT |
| [miniz_oxide](https://crates.io/crates/miniz_oxide) | 0.9.1 | MIT OR Zlib OR Apache-2.0 |
| [mio](https://crates.io/crates/mio) | 1.2.6 | MIT |
| [ml-kem](https://crates.io/crates/ml-kem) | 0.3.8 | Apache-2.0 OR MIT |
| [module-lattice](https://crates.io/crates/module-lattice) | 0.2.7 | Apache-2.0 OR MIT |
| [multiversion_no_op](https://crates.io/crates/multiversion_no_op) | 1.0.0 | Apache-2.0 OR MIT |
| [nix](https://crates.io/crates/nix) | 0.31.4 | MIT |
| [nix](https://crates.io/crates/nix) | 0.32.0 | MIT |
| [num](https://crates.io/crates/num) | 0.4.3 | MIT OR Apache-2.0 |
| [num-bigint](https://crates.io/crates/num-bigint) | 0.4.8 | MIT OR Apache-2.0 |
| [num-bigint](https://crates.io/crates/num-bigint) | 0.5.1 | MIT OR Apache-2.0 |
| [num-complex](https://crates.io/crates/num-complex) | 0.4.6 | MIT OR Apache-2.0 |
| [num-integer](https://crates.io/crates/num-integer) | 0.1.47 | MIT OR Apache-2.0 |
| [num-iter](https://crates.io/crates/num-iter) | 0.1.46 | MIT OR Apache-2.0 |
| [num-rational](https://crates.io/crates/num-rational) | 0.4.2 | MIT OR Apache-2.0 |
| [num-traits](https://crates.io/crates/num-traits) | 0.2.19 | MIT OR Apache-2.0 |
| [once_cell](https://crates.io/crates/once_cell) | 1.21.4 | MIT OR Apache-2.0 |
| [openssl-probe](https://crates.io/crates/openssl-probe) | 0.2.2 | MIT OR Apache-2.0 |
| [ordered-stream](https://crates.io/crates/ordered-stream) | 0.2.1 | MIT OR Apache-2.0 |
| [p256](https://crates.io/crates/p256) | 0.14.0 | Apache-2.0 OR MIT |
| [p384](https://crates.io/crates/p384) | 0.14.0 | Apache-2.0 OR MIT |
| [p521](https://crates.io/crates/p521) | 0.14.1 | Apache-2.0 OR MIT |
| [pageant](https://crates.io/crates/pageant) | 0.2.5 | Apache-2.0 |
| [parking](https://crates.io/crates/parking) | 2.2.1 | Apache-2.0 OR MIT |
| [pbkdf2](https://crates.io/crates/pbkdf2) | 0.13.0 | MIT OR Apache-2.0 |
| [pem-rfc7468](https://crates.io/crates/pem-rfc7468) | 1.0.0 | Apache-2.0 OR MIT |
| [percent-encoding](https://crates.io/crates/percent-encoding) | 2.3.2 | MIT OR Apache-2.0 |
| [pin-project-lite](https://crates.io/crates/pin-project-lite) | 0.2.19 | Apache-2.0 OR MIT |
| [piper](https://crates.io/crates/piper) | 0.2.5 | MIT OR Apache-2.0 |
| [pkcs1](https://crates.io/crates/pkcs1) | 0.8.0 | Apache-2.0 OR MIT |
| [pkcs5](https://crates.io/crates/pkcs5) | 0.8.1 | Apache-2.0 OR MIT |
| [pkcs8](https://crates.io/crates/pkcs8) | 0.11.0 | Apache-2.0 OR MIT |
| [polling](https://crates.io/crates/polling) | 3.12.0 | Apache-2.0 OR MIT |
| [poly1305](https://crates.io/crates/poly1305) | 0.9.1 | Apache-2.0 OR MIT |
| [polyval](https://crates.io/crates/polyval) | 0.7.3 | Apache-2.0 OR MIT |
| [primefield](https://crates.io/crates/primefield) | 0.14.0 | Apache-2.0 OR MIT |
| [primeorder](https://crates.io/crates/primeorder) | 0.14.0 | Apache-2.0 OR MIT |
| [proc-macro-crate](https://crates.io/crates/proc-macro-crate) | 3.5.0 | MIT OR Apache-2.0 |
| [proc-macro2](https://crates.io/crates/proc-macro2) | 1.0.107 | MIT OR Apache-2.0 |
| [quick-xml](https://crates.io/crates/quick-xml) | 0.42.0 | MIT |
| [quote](https://crates.io/crates/quote) | 1.0.47 | MIT OR Apache-2.0 |
| [r-efi](https://crates.io/crates/r-efi) | 7.2.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later |
| [rand](https://crates.io/crates/rand) | 0.10.5 | MIT OR Apache-2.0 |
| [rand_core](https://crates.io/crates/rand_core) | 0.10.1 | MIT OR Apache-2.0 |
| [regex](https://crates.io/crates/regex) | 1.13.2 | MIT OR Apache-2.0 |
| [regex-automata](https://crates.io/crates/regex-automata) | 0.4.19 | MIT OR Apache-2.0 |
| [regex-syntax](https://crates.io/crates/regex-syntax) | 0.8.12 | MIT OR Apache-2.0 |
| [rfc6979](https://crates.io/crates/rfc6979) | 0.6.0 | Apache-2.0 OR MIT |
| [ring](https://crates.io/crates/ring) | 0.17.14 | Apache-2.0 AND ISC |
| [rsa](https://crates.io/crates/rsa) | 0.10.0 | MIT OR Apache-2.0 |
| [russh](https://crates.io/crates/russh) | 0.67.1 | Apache-2.0 |
| [russh-cryptovec](https://crates.io/crates/russh-cryptovec) | 0.66.2 | Apache-2.0 |
| [russh-util](https://crates.io/crates/russh-util) | 0.66.0 | Apache-2.0 |
| [rust_xlsxwriter](https://crates.io/crates/rust_xlsxwriter) | 0.107.0 | MIT OR Apache-2.0 |
| [rustix](https://crates.io/crates/rustix) | 1.1.7 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| [rustls](https://crates.io/crates/rustls) | 0.23.49 | Apache-2.0 OR ISC OR MIT |
| [rustls-native-certs](https://crates.io/crates/rustls-native-certs) | 0.8.5 | Apache-2.0 OR ISC OR MIT |
| [rustls-pki-types](https://crates.io/crates/rustls-pki-types) | 1.16.0 | MIT OR Apache-2.0 |
| [rustls-platform-verifier](https://crates.io/crates/rustls-platform-verifier) | 0.7.1 | MIT OR Apache-2.0 |
| [rustls-platform-verifier-android](https://crates.io/crates/rustls-platform-verifier-android) | 0.2.0 | MIT OR Apache-2.0 |
| [rustls-webpki](https://crates.io/crates/rustls-webpki) | 0.103.17 | ISC |
| [rustversion](https://crates.io/crates/rustversion) | 1.0.23 | MIT OR Apache-2.0 |
| [salsa20](https://crates.io/crates/salsa20) | 0.11.0 | MIT OR Apache-2.0 |
| [schannel](https://crates.io/crates/schannel) | 0.1.31 | MIT |
| [scopeguard](https://crates.io/crates/scopeguard) | 1.2.0 | MIT OR Apache-2.0 |
| [scrypt](https://crates.io/crates/scrypt) | 0.12.0 | MIT OR Apache-2.0 |
| [sec1](https://crates.io/crates/sec1) | 0.8.1 | Apache-2.0 OR MIT |
| [secret-service](https://crates.io/crates/secret-service) | 5.2.0 | MIT OR Apache-2.0 |
| [security-framework](https://crates.io/crates/security-framework) | 3.7.0 | MIT OR Apache-2.0 |
| [security-framework-sys](https://crates.io/crates/security-framework-sys) | 2.17.0 | MIT OR Apache-2.0 |
| [serde](https://crates.io/crates/serde) | 1.0.230 | MIT OR Apache-2.0 |
| [serde_core](https://crates.io/crates/serde_core) | 1.0.230 | MIT OR Apache-2.0 |
| [serde_derive](https://crates.io/crates/serde_derive) | 1.0.230 | MIT OR Apache-2.0 |
| [serde_json](https://crates.io/crates/serde_json) | 1.0.157 | MIT OR Apache-2.0 |
| [serde_repr](https://crates.io/crates/serde_repr) | 0.1.21 | MIT OR Apache-2.0 |
| [sha1](https://crates.io/crates/sha1) | 0.11.0 | MIT OR Apache-2.0 |
| [sha2](https://crates.io/crates/sha2) | 0.11.3 | MIT OR Apache-2.0 |
| [sha3](https://crates.io/crates/sha3) | 0.12.0 | MIT OR Apache-2.0 |
| [shake](https://crates.io/crates/shake) | 0.1.0 | MIT OR Apache-2.0 |
| [signal-hook-registry](https://crates.io/crates/signal-hook-registry) | 1.4.9 | MIT OR Apache-2.0 |
| [signature](https://crates.io/crates/signature) | 3.0.0 | Apache-2.0 OR MIT |
| [simd-adler32](https://crates.io/crates/simd-adler32) | 0.3.10 | MIT |
| [simd_cesu8](https://crates.io/crates/simd_cesu8) | 1.2.1 | Apache-2.0 OR MIT |
| [simdutf8](https://crates.io/crates/simdutf8) | 0.1.5 | MIT OR Apache-2.0 |
| [slab](https://crates.io/crates/slab) | 0.4.12 | MIT |
| [socket2](https://crates.io/crates/socket2) | 0.6.7 | MIT OR Apache-2.0 |
| [spki](https://crates.io/crates/spki) | 0.8.1 | Apache-2.0 OR MIT |
| [sponge-cursor](https://crates.io/crates/sponge-cursor) | 0.1.0 | MIT OR Apache-2.0 |
| [ssh-cipher](https://crates.io/crates/ssh-cipher) | 0.4.0 | Apache-2.0 OR MIT |
| [ssh-derive](https://crates.io/crates/ssh-derive) | 0.4.2 | Apache-2.0 OR MIT |
| [ssh-encoding](https://crates.io/crates/ssh-encoding) | 0.4.3 | Apache-2.0 OR MIT |
| [ssh-key](https://crates.io/crates/ssh-key) | 0.7.1 | Apache-2.0 OR MIT |
| [subtle](https://crates.io/crates/subtle) | 2.6.1 | BSD-3-Clause |
| [syn](https://crates.io/crates/syn) | 2.0.119 | MIT OR Apache-2.0 |
| [syn](https://crates.io/crates/syn) | 3.0.10 | MIT OR Apache-2.0 |
| [tempfile](https://crates.io/crates/tempfile) | 3.27.0 | MIT OR Apache-2.0 |
| [thiserror](https://crates.io/crates/thiserror) | 2.0.24 | MIT OR Apache-2.0 |
| [thiserror-impl](https://crates.io/crates/thiserror-impl) | 2.0.24 | MIT OR Apache-2.0 |
| [tiny-keccak](https://crates.io/crates/tiny-keccak) | 2.0.2 | CC0-1.0 |
| [tinyvec](https://crates.io/crates/tinyvec) | 1.13.3 | Zlib OR Apache-2.0 OR MIT |
| [tokio](https://crates.io/crates/tokio) | 1.55.0 | MIT |
| [tokio-macros](https://crates.io/crates/tokio-macros) | 2.7.2 | MIT |
| [toml_datetime](https://crates.io/crates/toml_datetime) | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 |
| [toml_edit](https://crates.io/crates/toml_edit) | 0.25.22+spec-1.1.0 | MIT OR Apache-2.0 |
| [toml_parser](https://crates.io/crates/toml_parser) | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 |
| [tracing](https://crates.io/crates/tracing) | 0.1.45 | MIT |
| [tracing-attributes](https://crates.io/crates/tracing-attributes) | 0.1.32 | MIT |
| [tracing-core](https://crates.io/crates/tracing-core) | 0.1.37 | MIT |
| [typed-path](https://crates.io/crates/typed-path) | 0.13.0 | MIT OR Apache-2.0 |
| [typenum](https://crates.io/crates/typenum) | 1.20.1 | MIT OR Apache-2.0 |
| [uds_windows](https://crates.io/crates/uds_windows) | 1.2.1 | MIT |
| [unicode-ident](https://crates.io/crates/unicode-ident) | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| [unicode-normalization](https://crates.io/crates/unicode-normalization) | 0.1.26 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| [universal-hash](https://crates.io/crates/universal-hash) | 0.6.1 | MIT OR Apache-2.0 |
| [untrusted](https://crates.io/crates/untrusted) | 0.9.0 | ISC |
| [ureq](https://crates.io/crates/ureq) | 3.6.1 | MIT OR Apache-2.0 |
| [ureq-proto](https://crates.io/crates/ureq-proto) | 0.7.3 | MIT OR Apache-2.0 |
| [utf8-zero](https://crates.io/crates/utf8-zero) | 0.8.1 | MIT OR Apache-2.0 |
| [uuid](https://crates.io/crates/uuid) | 1.30.0 | Apache-2.0 OR MIT |
| [wasi](https://crates.io/crates/wasi) | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| [wasm-bindgen](https://crates.io/crates/wasm-bindgen) | 0.2.130 | MIT OR Apache-2.0 |
| [wasm-bindgen-futures](https://crates.io/crates/wasm-bindgen-futures) | 0.4.80 | MIT OR Apache-2.0 |
| [wasm-bindgen-macro](https://crates.io/crates/wasm-bindgen-macro) | 0.2.130 | MIT OR Apache-2.0 |
| [wasm-bindgen-macro-support](https://crates.io/crates/wasm-bindgen-macro-support) | 0.2.130 | MIT OR Apache-2.0 |
| [wasm-bindgen-shared](https://crates.io/crates/wasm-bindgen-shared) | 0.2.130 | MIT OR Apache-2.0 |
| [web-time](https://crates.io/crates/web-time) | 1.1.0 | MIT OR Apache-2.0 |
| [webpki-root-certs](https://crates.io/crates/webpki-root-certs) | 1.0.12 | CDLA-Permissive-2.0 |
| [webpki-roots](https://crates.io/crates/webpki-roots) | 1.0.12 | CDLA-Permissive-2.0 |
| [windows](https://crates.io/crates/windows) | 0.62.2 | MIT OR Apache-2.0 |
| [windows-collections](https://crates.io/crates/windows-collections) | 0.3.2 | MIT OR Apache-2.0 |
| [windows-core](https://crates.io/crates/windows-core) | 0.62.2 | MIT OR Apache-2.0 |
| [windows-future](https://crates.io/crates/windows-future) | 0.3.2 | MIT OR Apache-2.0 |
| [windows-implement](https://crates.io/crates/windows-implement) | 0.60.2 | MIT OR Apache-2.0 |
| [windows-interface](https://crates.io/crates/windows-interface) | 0.59.3 | MIT OR Apache-2.0 |
| [windows-link](https://crates.io/crates/windows-link) | 0.100.0 | MIT OR Apache-2.0 |
| [windows-link](https://crates.io/crates/windows-link) | 0.101.0 | MIT OR Apache-2.0 |
| [windows-link](https://crates.io/crates/windows-link) | 0.2.1 | MIT OR Apache-2.0 |
| [windows-native-keyring-store](https://crates.io/crates/windows-native-keyring-store) | 1.1.0 | MIT OR Apache-2.0 |
| [windows-numerics](https://crates.io/crates/windows-numerics) | 0.3.1 | MIT OR Apache-2.0 |
| [windows-result](https://crates.io/crates/windows-result) | 0.4.1 | MIT OR Apache-2.0 |
| [windows-strings](https://crates.io/crates/windows-strings) | 0.5.1 | MIT OR Apache-2.0 |
| [windows-sys](https://crates.io/crates/windows-sys) | 0.101.0 | MIT OR Apache-2.0 |
| [windows-sys](https://crates.io/crates/windows-sys) | 0.52.0 | MIT OR Apache-2.0 |
| [windows-sys](https://crates.io/crates/windows-sys) | 0.61.2 | MIT OR Apache-2.0 |
| [windows-targets](https://crates.io/crates/windows-targets) | 0.52.6 | MIT OR Apache-2.0 |
| [windows-threading](https://crates.io/crates/windows-threading) | 0.2.1 | MIT OR Apache-2.0 |
| [windows_aarch64_gnullvm](https://crates.io/crates/windows_aarch64_gnullvm) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_aarch64_msvc](https://crates.io/crates/windows_aarch64_msvc) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_i686_gnu](https://crates.io/crates/windows_i686_gnu) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_i686_gnullvm](https://crates.io/crates/windows_i686_gnullvm) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_i686_msvc](https://crates.io/crates/windows_i686_msvc) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_x86_64_gnu](https://crates.io/crates/windows_x86_64_gnu) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_x86_64_gnullvm](https://crates.io/crates/windows_x86_64_gnullvm) | 0.52.6 | MIT OR Apache-2.0 |
| [windows_x86_64_msvc](https://crates.io/crates/windows_x86_64_msvc) | 0.52.6 | MIT OR Apache-2.0 |
| [winnow](https://crates.io/crates/winnow) | 1.0.5 | MIT |
| [wnaf](https://crates.io/crates/wnaf) | 0.14.1 | Apache-2.0 OR MIT |
| [zbus](https://crates.io/crates/zbus) | 5.19.0 | MIT |
| [zbus-secret-service-keyring-store](https://crates.io/crates/zbus-secret-service-keyring-store) | 1.0.1 | MIT OR Apache-2.0 |
| [zbus_macros](https://crates.io/crates/zbus_macros) | 5.19.0 | MIT |
| [zbus_names](https://crates.io/crates/zbus_names) | 4.3.5 | MIT |
| [zcheapstr](https://crates.io/crates/zcheapstr) | 1.4.0 | MIT |
| [zerocopy](https://crates.io/crates/zerocopy) | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| [zerocopy-derive](https://crates.io/crates/zerocopy-derive) | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |
| [zeroize](https://crates.io/crates/zeroize) | 1.9.2 | Apache-2.0 OR MIT |
| [zeroize_derive](https://crates.io/crates/zeroize_derive) | 1.5.0 | Apache-2.0 OR MIT |
| [zip](https://crates.io/crates/zip) | 9.10.1 | MIT |
| [zlib-rs](https://crates.io/crates/zlib-rs) | 0.6.10 | Zlib |
| [zmij](https://crates.io/crates/zmij) | 1.0.23 | MIT |
| [zopfli](https://crates.io/crates/zopfli) | 0.8.4 | Apache-2.0 |
| [zvariant](https://crates.io/crates/zvariant) | 5.15.1 | MIT |
| [zvariant_derive](https://crates.io/crates/zvariant_derive) | 5.15.1 | MIT |
| [zvariant_utils](https://crates.io/crates/zvariant_utils) | 4.2.0 | MIT |

### Flutter packages

Flutter itself is BSD-3-Clause. The app uses, each under the licence on its page:

- [code_assets](https://pub.dev/packages/code_assets) 2.2.0
- [ffi](https://pub.dev/packages/ffi) 2.2.0
- [file_selector](https://pub.dev/packages/file_selector) 1.1.0
- [flutter_svg](https://pub.dev/packages/flutter_svg) 2.6.0
- [hooks](https://pub.dev/packages/hooks) 2.2.0
- [material_ui](https://pub.dev/packages/material_ui) 1.14.0
- [pdf](https://pub.dev/packages/pdf) 3.14.0
