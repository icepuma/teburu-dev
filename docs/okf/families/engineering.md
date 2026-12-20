---
type: Function Family
title: "Engineering"
description: "54 catalog entries in the Engineering family: 54 supported, 0 capability-gated, 0 excluded by ADR."
tags: ["functions", "engineering"]
status: stable
generated: { by: "process:teburu-xtask", at: "2026-12-20T00:00:00Z" }
verified: { by: "process:teburu-xtask-functions-check", at: "2026-12-20T00:00:00Z" }
sources:
  - id: "inventory"
    resource: "https://github.com/icepuma/teburu-dev/blob/main/docs/functions/inventory.json"
    title: "Teburu worksheet-function inventory"
  - id: "excel-reference"
    resource: "https://support.microsoft.com/en-us/office/excel-functions-alphabetical-b3944572-255d-4efb-bb96-c6d90033e188"
    title: "Excel functions (alphabetical)"
x-teburu-family: "engineering"
x-teburu-counts: { total: 54, supported: 54, capability_gated: 0, excluded_by_adr: 0 }
---

# Functions

54 catalog entries in the Engineering family. 54 are `supported`, 0 are `capability_gated`, and 0 are `excluded_by_adr`.

See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.

| Function | State | Arity | Prefix | Capabilities | Description | Source |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| [`BESSELI`](https://support.microsoft.com/en-us/excel/functions/besseli-function) | `supported` | 2 | — | — | Returns the modified Bessel function In(x) | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`BESSELJ`](https://support.microsoft.com/en-us/excel/functions/besselj-function) | `supported` | 2 | — | — | Returns the Bessel function Jn(x) | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`BESSELK`](https://support.microsoft.com/en-us/excel/functions/besselk-function) | `supported` | 2 | — | — | Returns the modified Bessel function Kn(x) | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`BESSELY`](https://support.microsoft.com/en-us/excel/functions/bessely-function) | `supported` | 2 | — | — | Returns the Bessel function Yn(x) | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`BIN2DEC`](https://support.microsoft.com/en-us/excel/functions/bin2dec-function) | `supported` | 1 | — | — | Converts a binary number to decimal | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`BIN2HEX`](https://support.microsoft.com/en-us/excel/functions/bin2hex-function) | `supported` | 1–2 | — | — | Converts a binary number to hexadecimal | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`BIN2OCT`](https://support.microsoft.com/en-us/excel/functions/bin2oct-function) | `supported` | 1–2 | — | — | Converts a binary number to octal | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`BITAND`](https://support.microsoft.com/en-us/excel/functions/bitand-function) | `supported` | 2 | — | — | Returns a 'Bitwise And' of two numbers | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`BITLSHIFT`](https://support.microsoft.com/en-us/excel/functions/bitlshift-function) | `supported` | 2 | — | — | Returns a value number shifted left by shift_amount bits | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`BITOR`](https://support.microsoft.com/en-us/excel/functions/bitor-function) | `supported` | 2 | — | — | Returns a bitwise OR of 2 numbers | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`BITRSHIFT`](https://support.microsoft.com/en-us/excel/functions/bitrshift-function) | `supported` | 2 | — | — | Returns a value number shifted right by shift_amount bits | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`BITXOR`](https://support.microsoft.com/en-us/excel/functions/bitxor-function) | `supported` | 2 | — | — | Returns a bitwise 'Exclusive Or' of two numbers | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`COMPLEX`](https://support.microsoft.com/en-us/excel/functions/complex-function) | `supported` | 2–3 | — | — | Converts real and imaginary coefficients into a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`CONVERT`](https://support.microsoft.com/en-us/excel/functions/convert-function) | `supported` | 3 | — | — | Converts a number from one measurement system to another | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`DEC2BIN`](https://support.microsoft.com/en-us/excel/functions/dec2bin-function) | `supported` | 1–2 | — | — | Converts a decimal number to binary | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`DEC2HEX`](https://support.microsoft.com/en-us/excel/functions/dec2hex-function) | `supported` | 1–2 | — | — | Converts a decimal number to hexadecimal | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`DEC2OCT`](https://support.microsoft.com/en-us/excel/functions/dec2oct-function) | `supported` | 1–2 | — | — | Converts a decimal number to octal | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`DELTA`](https://support.microsoft.com/en-us/excel/functions/delta-function) | `supported` | 1–2 | — | — | Tests whether two values are equal | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`ERF`](https://support.microsoft.com/en-us/excel/functions/erf-function) | `supported` | 1–2 | — | — | Returns the error function | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`ERF.PRECISE`](https://support.microsoft.com/en-us/excel/functions/erf-precise-function) | `supported` | 1 | — | — | Returns the error function | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`ERFC`](https://support.microsoft.com/en-us/excel/functions/erfc-function) | `supported` | 1 | — | — | Returns the complementary error function | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`ERFC.PRECISE`](https://support.microsoft.com/en-us/excel/functions/erfc-precise-function) | `supported` | 1 | — | — | Returns the complementary ERF function integrated between x and infinity | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`GESTEP`](https://support.microsoft.com/en-us/excel/functions/gestep-function) | `supported` | 1–2 | — | — | Tests whether a number is greater than a threshold value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`HEX2BIN`](https://support.microsoft.com/en-us/excel/functions/hex2bin-function) | `supported` | 1–2 | — | — | Converts a hexadecimal number to binary | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`HEX2DEC`](https://support.microsoft.com/en-us/excel/functions/hex2dec-function) | `supported` | 1 | — | — | Converts a hexadecimal number to decimal | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`HEX2OCT`](https://support.microsoft.com/en-us/excel/functions/hex2oct-function) | `supported` | 1–2 | — | — | Converts a hexadecimal number to octal | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMABS`](https://support.microsoft.com/en-us/excel/functions/imabs-function) | `supported` | 1 | — | — | Returns the absolute value (modulus) of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMAGINARY`](https://support.microsoft.com/en-us/excel/functions/imaginary-function) | `supported` | 1 | — | — | Returns the imaginary coefficient of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMARGUMENT`](https://support.microsoft.com/en-us/excel/functions/imargument-function) | `supported` | 1 | — | — | Returns the argument theta, an angle expressed in radians | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMCONJUGATE`](https://support.microsoft.com/en-us/excel/functions/imconjugate-function) | `supported` | 1 | — | — | Returns the complex conjugate of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMCOS`](https://support.microsoft.com/en-us/excel/functions/imcos-function) | `supported` | 1 | — | — | Returns the cosine of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMCOSH`](https://support.microsoft.com/en-us/excel/functions/imcosh-function) | `supported` | 1 | — | — | Returns the hyperbolic cosine of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMCOT`](https://support.microsoft.com/en-us/excel/functions/imcot-function) | `supported` | 1 | — | — | Returns the cotangent of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMCSC`](https://support.microsoft.com/en-us/excel/functions/imcsc-function) | `supported` | 1 | — | — | Returns the cosecant of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMCSCH`](https://support.microsoft.com/en-us/excel/functions/imcsch-function) | `supported` | 1 | — | — | Returns the hyperbolic cosecant of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMDIV`](https://support.microsoft.com/en-us/excel/functions/imdiv-function) | `supported` | 2 | — | — | Returns the quotient of two complex numbers | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMEXP`](https://support.microsoft.com/en-us/excel/functions/imexp-function) | `supported` | 1 | — | — | Returns the exponential of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMLN`](https://support.microsoft.com/en-us/excel/functions/imln-function) | `supported` | 1 | — | — | Returns the natural logarithm of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMLOG10`](https://support.microsoft.com/en-us/excel/functions/imlog10-function) | `supported` | 1 | — | — | Returns the base-10 logarithm of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMLOG2`](https://support.microsoft.com/en-us/excel/functions/imlog2-function) | `supported` | 1 | — | — | Returns the base-2 logarithm of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMPOWER`](https://support.microsoft.com/en-us/excel/functions/impower-function) | `supported` | 2 | — | — | Returns a complex number raised to an integer power | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMPRODUCT`](https://support.microsoft.com/en-us/excel/functions/improduct-function) | `supported` | 1+ | — | — | Returns the product of complex numbers | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMREAL`](https://support.microsoft.com/en-us/excel/functions/imreal-function) | `supported` | 1 | — | — | Returns the real coefficient of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMSEC`](https://support.microsoft.com/en-us/excel/functions/imsec-function) | `supported` | 1 | — | — | Returns the secant of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMSECH`](https://support.microsoft.com/en-us/excel/functions/imsech-function) | `supported` | 1 | — | — | Returns the hyperbolic secant of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMSIN`](https://support.microsoft.com/en-us/excel/functions/imsin-function) | `supported` | 1 | — | — | Returns the sine of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMSINH`](https://support.microsoft.com/en-us/excel/functions/imsinh-function) | `supported` | 1 | — | — | Returns the hyperbolic sine of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMSQRT`](https://support.microsoft.com/en-us/excel/functions/imsqrt-function) | `supported` | 1 | — | — | Returns the square root of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMSUB`](https://support.microsoft.com/en-us/excel/functions/imsub-function) | `supported` | 2 | — | — | Returns the difference between two complex numbers | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMSUM`](https://support.microsoft.com/en-us/excel/functions/imsum-function) | `supported` | 1+ | — | — | Returns the sum of complex numbers | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`IMTAN`](https://support.microsoft.com/en-us/excel/functions/imtan-function) | `supported` | 1 | — | — | Returns the tangent of a complex number | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`OCT2BIN`](https://support.microsoft.com/en-us/excel/functions/oct2bin-function) | `supported` | 1–2 | — | — | Converts an octal number to binary | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`OCT2DEC`](https://support.microsoft.com/en-us/excel/functions/oct2dec-function) | `supported` | 1 | — | — | Converts an octal number to decimal | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |
| [`OCT2HEX`](https://support.microsoft.com/en-us/excel/functions/oct2hex-function) | `supported` | 1–2 | — | — | Converts an octal number to hexadecimal | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/engineering.rs) |

# Related

- [Bundle index](../index.md)
- [Usage guide](../usage.md)
- [Gap register](../gaps.md)
- [Verification notes](../verification.md)
