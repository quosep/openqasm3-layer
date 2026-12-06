# Quosep OpenQASM 3 Layer

Bidirectional interchange between the Quosep Circuit Intermediate Representation (QCI 1.0) and the QCI-compatible straight-line subset of OpenQASM 3.0.

This crate is intentionally a **semantic adapter**, not a simulator and not a claim of full OpenQASM 3 language support. It accepts the declarations and operations that can be represented losslessly by QCI 1.0, and rejects unsupported constructs rather than silently changing their meaning.

## Supported subset

- `OPENQASM 3.0;` version declaration.
- `include "stdgates.inc";` (recognized; built-ins are implemented by this adapter).
- Scalar and fixed-size register declarations: `qubit`, `qubit[n]`, `bit`, `bit[n]`.
- QCI gates: `id/i`, `x`, `y`, `z`, `h`, `s`, `sdg`, `t`, `tdg`, `rx`, `ry`, `rz`, `cz`, `swap`.
- `ctrl @` and `negctrl @` gate modifiers, including multiple controls.
- Constant arithmetic expressions for rotation angles, including `pi`.
- Measurement assignment (`c[i] = measure q[j];` and `measure q[j] -> c[i];`), reset, and barriers.
- Register indexing and whole-register gate/barrier operands where their expansion is unambiguous.

## Explicitly unsupported

Dynamic control flow (`if`, loops, switches), gate definitions, custom gates, symbolic/runtime parameters, timing and pulse instructions, arrays other than fixed quantum/classical registers, opaque declarations, and operations not represented by QCI 1.0 are rejected with a diagnostic.

QCI initializes all qubits and classical bits to zero. This adapter therefore only imports OpenQASM programs whose declarations have compatible default initialization semantics. It does not silently lower unsupported initialization or discard unknown statements.

## API

- `from_openqasm(source: &str) -> Result<Circuit, ImportError>`
- `to_openqasm(circuit: &Circuit) -> Result<String, ExportError>`

The exporter emits canonical source using one `q` register and one `c` register. Empty registers are omitted. QCI operation IDs and feature metadata are not representable in this OpenQASM subset; non-empty required/optional feature lists are rejected, and operation IDs are intentionally not emitted.

## Examples

```rust
use quosep_openqasm3_layer::{from_openqasm, to_openqasm};

let circuit = from_openqasm(r#"
    OPENQASM 3.0;
    include "stdgates.inc";
    qubit[2] q;
    bit[1] c;
    h q[0];
    ctrl @ x q[0], q[1];
    c[0] = measure q[1];
"#).unwrap();

let source = to_openqasm(&circuit).unwrap();
let round_tripped = from_openqasm(&source).unwrap();
assert_eq!(circuit, round_tripped);
```

## Development

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
```

The normative QCI semantics live in [quosep/docs](https://github.com/quosep/docs). OpenQASM syntax follows the [OpenQASM 3 language specification](https://openqasm.com/).
