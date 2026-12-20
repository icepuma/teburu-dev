---
type: Function Family
title: "Compatibility"
description: "40 catalog entries in the Compatibility family: 40 supported, 0 capability-gated, 0 excluded by ADR."
tags: ["functions", "compatibility"]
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
x-teburu-family: "compatibility"
x-teburu-counts: { total: 40, supported: 40, capability_gated: 0, excluded_by_adr: 0 }
---

# Functions

40 catalog entries in the Compatibility family. 40 are `supported`, 0 are `capability_gated`, and 0 are `excluded_by_adr`.

See [how to use functions](../usage.md) for evaluation examples and the [gap register](../gaps.md) for capability requirements and exclusions.

| Function | State | Arity | Prefix | Capabilities | Description | Source |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| [`BETADIST`](https://support.microsoft.com/en-us/excel/functions/betadist-function) | `supported` | 3–5 | — | — | Returns the beta cumulative distribution function | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`BETAINV`](https://support.microsoft.com/en-us/excel/functions/betainv-function) | `supported` | 3–5 | — | — | Returns the inverse of the cumulative distribution function for a specified beta distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`BINOMDIST`](https://support.microsoft.com/en-us/excel/functions/binomdist-function) | `supported` | 4 | — | — | Returns the individual term binomial distribution probability | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`CEILING`](https://support.microsoft.com/en-us/excel/functions/ceiling-function) | `supported` | 2 | — | — | Rounds a number to the nearest integer or to the nearest multiple of significance | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/math.rs) |
| [`CHIDIST`](https://support.microsoft.com/en-us/excel/functions/chidist-function) | `supported` | 2 | — | — | Returns the one-tailed probability of the chi-squared distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`CHIINV`](https://support.microsoft.com/en-us/excel/functions/chiinv-function) | `supported` | 2 | — | — | Returns the inverse of the one-tailed probability of the chi-squared distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`CHITEST`](https://support.microsoft.com/en-us/excel/functions/chitest-function) | `supported` | 2 | — | — | Returns the test for independence | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`CONFIDENCE`](https://support.microsoft.com/en-us/excel/functions/confidence-function) | `supported` | 3 | — | — | Returns the confidence interval for a population mean | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`COVAR`](https://support.microsoft.com/en-us/excel/functions/covar-function) | `supported` | 2 | — | — | Returns covariance, the average of the products of paired deviations | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/statistical.rs) |
| [`CRITBINOM`](https://support.microsoft.com/en-us/excel/functions/critbinom-function) | `supported` | 3 | — | — | Returns the smallest value for which the cumulative binomial distribution is less than or equal to a criterion value | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`EXPONDIST`](https://support.microsoft.com/en-us/excel/functions/expondist-function) | `supported` | 3 | — | — | Returns the exponential distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`FDIST`](https://support.microsoft.com/en-us/excel/functions/fdist-function) | `supported` | 3 | — | — | Returns the F probability distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`FINV`](https://support.microsoft.com/en-us/excel/functions/finv-function) | `supported` | 3 | — | — | Returns the inverse of the F probability distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`FLOOR`](https://support.microsoft.com/en-us/excel/functions/floor-function) | `supported` | 2 | — | — | Rounds a number down, toward zero | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/math.rs) |
| [`FTEST`](https://support.microsoft.com/en-us/excel/functions/ftest-function) | `supported` | 2 | — | — | Returns the result of an F-test | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`GAMMADIST`](https://support.microsoft.com/en-us/excel/functions/gammadist-function) | `supported` | 4 | — | — | Returns the gamma distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`GAMMAINV`](https://support.microsoft.com/en-us/excel/functions/gammainv-function) | `supported` | 3 | — | — | Returns the inverse of the gamma cumulative distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`HYPGEOMDIST`](https://support.microsoft.com/en-us/excel/functions/hypgeomdist-function) | `supported` | 4 | — | — | Returns the hypergeometric distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`LOGINV`](https://support.microsoft.com/en-us/excel/functions/loginv-function) | `supported` | 3 | — | — | Returns the inverse of the lognormal cumulative distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`LOGNORMDIST`](https://support.microsoft.com/en-us/excel/functions/lognormdist-function) | `supported` | 3 | — | — | Returns the cumulative lognormal distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`MODE`](https://support.microsoft.com/en-us/excel/functions/mode-function) | `supported` | 1+ | — | — | Returns the most common value in a data set | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/statistical.rs) |
| [`NEGBINOMDIST`](https://support.microsoft.com/en-us/excel/functions/negbinomdist-function) | `supported` | 3 | — | — | Returns the negative binomial distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`NORM.INV`](https://support.microsoft.com/en-us/excel/functions/norm-inv-function) | `supported` | 3 | _xlfn. | — | Returns the inverse of the normal cumulative distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`NORMDIST`](https://support.microsoft.com/en-us/excel/functions/normdist-function) | `supported` | 4 | — | — | Returns the normal cumulative distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`NORMSDIST`](https://support.microsoft.com/en-us/excel/functions/normsdist-function) | `supported` | 1 | — | — | Returns the standard normal cumulative distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`NORMSINV`](https://support.microsoft.com/en-us/excel/functions/normsinv-function) | `supported` | 1 | — | — | Returns the inverse of the standard normal cumulative distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`PERCENTILE`](https://support.microsoft.com/en-us/excel/functions/percentile-function) | `supported` | 2 | — | — | Returns the k-th percentile of values in a range | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/statistical.rs) |
| [`PERCENTRANK`](https://support.microsoft.com/en-us/excel/functions/percentrank-function) | `supported` | 2–3 | — | — | Returns the percentage rank of a value in a data set | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/statistical.rs) |
| [`POISSON`](https://support.microsoft.com/en-us/excel/functions/poisson-function) | `supported` | 3 | — | — | Returns the Poisson distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`QUARTILE`](https://support.microsoft.com/en-us/excel/functions/quartile-function) | `supported` | 2 | — | — | Returns the quartile of a data set | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/statistical.rs) |
| [`RANK`](https://support.microsoft.com/en-us/excel/functions/rank-function) | `supported` | 2–3 | — | — | Returns the rank of a number in a list of numbers | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/statistical.rs) |
| [`STDEV`](https://support.microsoft.com/en-us/excel/functions/stdev-function) | `supported` | 1+ | — | — | Estimates standard deviation based on a sample | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/statistical.rs) |
| [`STDEVP`](https://support.microsoft.com/en-us/excel/functions/stdevp-function) | `supported` | 1+ | — | — | Calculates standard deviation based on the entire population | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/statistical.rs) |
| [`TDIST`](https://support.microsoft.com/en-us/excel/functions/tdist-function) | `supported` | 3 | — | — | Returns the Student's t-distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`TINV`](https://support.microsoft.com/en-us/excel/functions/tinv-function) | `supported` | 2 | — | — | Returns the inverse of the Student's t-distribution | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`TTEST`](https://support.microsoft.com/en-us/excel/functions/ttest-function) | `supported` | 4 | — | — | Returns the probability associated with a Student's t-test | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`VAR`](https://support.microsoft.com/en-us/excel/functions/var-function) | `supported` | 1+ | — | — | Estimates variance based on a sample | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/statistical.rs) |
| [`VARP`](https://support.microsoft.com/en-us/excel/functions/varp-function) | `supported` | 1+ | — | — | Calculates variance based on the entire population | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/statistical.rs) |
| [`WEIBULL`](https://support.microsoft.com/en-us/excel/functions/weibull-function) | `supported` | 4 | — | — | Calculates variance based on the entire population, including numbers, text, and logical values | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |
| [`ZTEST`](https://support.microsoft.com/en-us/excel/functions/ztest-function) | `supported` | 2–3 | — | — | Returns the one-tailed probability-value of a z-test | [source](https://github.com/icepuma/teburu-dev/blob/main/crates/teburu-functions/src/builtins/distributions.rs) |

# Related

- [Bundle index](../index.md)
- [Usage guide](../usage.md)
- [Gap register](../gaps.md)
- [Verification notes](../verification.md)
