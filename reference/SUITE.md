# YAML test suite results

Written by `suite_report.py` from tag v2022-01-17. Don't edit it by hand: the reasons are in that script.

| | Cases | Accepted by compat | Accepted by fixed |
|---|---|---|---|
| Valid | 312 | 255 | 299 |
| Invalid | 94 | 14 | 14 |

"Accepted" means no syntax error. Compared with the suite's `tree`, compat reads the content of 250 accepted valid cases correctly, and fixed 297. Files that needed compat rules in fixed mode: none.

## Valid and accepted, but read differently from the suite (2)

| Case | Name | Result | Reason |
|---|---|---|---|
| JEF9-02 | Trailing whitespace in streams | accepted | The file ends in a line of only spaces, without a line break, inside a block scalar. The suite expects one more line break in the value. The same in compat. |
| L24T-01 | Trailing line of spaces | accepted | The file ends in a line of only spaces, without a line break, inside a block scalar. The suite expects one more line break in the value. The same in compat. |

## Valid, but still rejected in fixed mode (13)

| Case | Name | Result | Reason |
|---|---|---|---|
| 2JQS | Block Mapping with Missing Keys | `1:1 expected <block end>, but found ':'` | Empty key. Spec section 3, "Known, not fixed". |
| 2SXE | Anchors With Colon in Name | `1:8 mapping values are not allowed here` | Anchor name ending in `:`. Spec section 3, "Known, not fixed": policy 2 wins. |
| 6M2F | Aliases in Explicit Block Mapping | `3:1 expected <block end>, but found ':'` | Empty key. Spec section 3, "Known, not fixed". |
| CFD4 | Empty implicit key in single pair flow sequences | `1:5 expected the node content, but found ':'` | Empty key. Spec section 3, "Known, not fixed". |
| FRK4 | Spec Example 7.3. Completely Empty Flow Nodes | `3:3 expected the node content, but found ':'` | Empty key. Spec section 3, "Known, not fixed". |
| M2N8-00 | Question mark edge cases | `1:5 expected <block end>, but found ':'` | Empty key. Spec section 3, "Known, not fixed". |
| NHX8 | Empty Lines at End of Document | `1:1 expected <block end>, but found ':'` | Empty key. Spec section 3, "Known, not fixed". |
| NKF9 | Empty keys in block and flow mapping | `3:1 expected <block end>, but found ':'` | Empty key. Spec section 3, "Known, not fixed". |
| S3PD | Spec Example 8.18. Implicit Block Mapping Entries | `2:1 expected <block end>, but found ':'` | Empty key. Spec section 3, "Known, not fixed". |
| SM9W-01 | Single character streams | `1:1 expected <block end>, but found ':'` | Empty key. Spec section 3, "Known, not fixed". |
| UKK6-00 | Syntax character edge cases | `1:3 expected <block end>, but found ':'` | Empty key. Spec section 3, "Known, not fixed". |
| W5VH | Allowed characters in alias | `1:16 mapping values are not allowed here` | Anchor name ending in `:`. Spec section 3, "Known, not fixed": policy 2 wins. |
| ZYU8-02 | Directive variants | `1:11 expected a comment or a line break, but found '1'` | A second version number after `%YAML 1.1`. No fix covers it, and the suite itself skips this file as "not at all usefully valid". |

## Invalid, rejected by compat, but accepted by fixed (0)

None.

## Invalid, but accepted in both modes (14)

Policy 2 keeps these: 9C9N, 9HCY, 9JBA, CVW2, DK95-01, EB22, G5U8, MUS6-01, QB6E, RHX7, S98Z, SU5Z, U99R, YJV2.
