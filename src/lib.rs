//! Bidirectional adapter between QCI 0.4.0 and a lossless OpenQASM 3 subset.

use std::collections::HashMap;

use quosep_qci::{Circuit, Control, Gate, GateOperation, Operation, Parameter};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ImportError {
    #[error("OpenQASM 3 syntax error at {line}:{column}: {message}")]
    Syntax {
        line: usize,
        column: usize,
        message: String,
    },
    #[error("unsupported OpenQASM 3 construct at {line}:{column}: {construct}")]
    Unsupported {
        line: usize,
        column: usize,
        construct: String,
    },
    #[error("imported circuit violates QCI 1.0: {0}")]
    InvalidCircuit(#[from] quosep_qci::ValidationError),
}

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("circuit violates QCI 1.0: {0}")]
    InvalidCircuit(#[from] quosep_qci::ValidationError),
    #[error("QCI feature metadata cannot be represented by the OpenQASM 3 subset: {0}")]
    UnsupportedFeatures(String),
}

/// Parse a QCI-compatible OpenQASM 3.0 program into QCI 1.0.
///
/// This deliberately rejects dynamic control flow and any source construct
/// that cannot be represented without semantic loss in QCI 1.0.
pub fn from_openqasm(source: &str) -> Result<Circuit, ImportError> {
    Parser::new(source)?.parse()
}

/// Emit canonical OpenQASM 3.0 for a QCI 1.0 circuit.
pub fn to_openqasm(circuit: &Circuit) -> Result<String, ExportError> {
    circuit.validate()?;
    if !circuit.required_features.is_empty() || !circuit.optional_features.is_empty() {
        let mut features = circuit.required_features.clone();
        features.extend(circuit.optional_features.iter().cloned());
        features.sort();
        features.dedup();
        return Err(ExportError::UnsupportedFeatures(features.join(", ")));
    }

    let mut out = String::from("OPENQASM 3.0;\ninclude \"stdgates.inc\";\n");
    if circuit.num_qubits > 0 {
        out.push_str(&format!("qubit[{}] q;\n", circuit.num_qubits));
    }
    if circuit.num_clbits > 0 {
        out.push_str(&format!("bit[{}] c;\n", circuit.num_clbits));
    }

    for operation in &circuit.operations {
        match operation {
            Operation::Gate(gate) => {
                for control in &gate.controls {
                    out.push_str(if control.value {
                        "ctrl @ "
                    } else {
                        "negctrl @ "
                    });
                }
                out.push_str(gate_name(gate.gate));
                if !gate.params.is_empty() {
                    out.push('(');
                    for (i, parameter) in gate.params.iter().enumerate() {
                        if i > 0 {
                            out.push_str(", ");
                        }
                        out.push_str(&format_float(parameter.value));
                    }
                    out.push(')');
                }
                out.push(' ');
                let mut operands = Vec::with_capacity(gate.controls.len() + gate.targets.len());
                operands.extend(gate.controls.iter().map(|c| format!("q[{}]", c.qubit)));
                operands.extend(gate.targets.iter().map(|q| format!("q[{q}]")));
                out.push_str(&operands.join(", "));
                out.push_str(";\n");
            }
            Operation::Measure { qubit, target, .. } => {
                out.push_str(&format!("c[{target}] = measure q[{qubit}];\n"));
            }
            Operation::Reset { qubit, .. } => {
                out.push_str(&format!("reset q[{qubit}];\n"));
            }
            Operation::IfElse { .. } => {
                return Err(ExportError::UnsupportedFeatures(
                    "dynamic.classical_if".into(),
                ));
            }
            Operation::Barrier { qubits, .. } => {
                if qubits.is_empty() {
                    out.push_str("barrier;\n");
                } else {
                    let operands = qubits.iter().map(|q| format!("q[{q}]")).collect::<Vec<_>>();
                    out.push_str(&format!("barrier {};\n", operands.join(", ")));
                }
            }
        }
    }
    Ok(out)
}

fn gate_name(gate: Gate) -> &'static str {
    match gate {
        Gate::I => "id",
        Gate::X => "x",
        Gate::Y => "y",
        Gate::Z => "z",
        Gate::H => "h",
        Gate::S => "s",
        Gate::Sdg => "sdg",
        Gate::T => "t",
        Gate::Tdg => "tdg",
        Gate::Rx => "rx",
        Gate::Ry => "ry",
        Gate::Rz => "rz",
        Gate::Cz => "cz",
        Gate::Swap => "swap",
    }
}

fn format_float(value: f64) -> String {
    let mut value = format!("{value:.17}");
    while value.contains('.') && value.ends_with('0') {
        value.pop();
    }
    if value.ends_with('.') {
        value.push('0');
    }
    value
}

#[derive(Debug, Clone, PartialEq)]
enum TokenKind {
    Ident(String),
    Number(String),
    String(String),
    Symbol(char),
    End,
}

#[derive(Debug, Clone)]
struct Token {
    kind: TokenKind,
    line: usize,
    column: usize,
}

fn lex(source: &str) -> Result<Vec<Token>, ImportError> {
    let chars = source.char_indices().collect::<Vec<_>>();
    let mut tokens = Vec::new();
    let mut i = 0;
    let mut line = 1;
    let mut column = 1;
    while i < chars.len() {
        let (byte, ch) = chars[i];
        let next = chars.get(i + 1).map(|(_, c)| *c);
        if ch.is_whitespace() {
            if ch == '\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
            i += 1;
            continue;
        }
        if ch == '/' && next == Some('/') {
            while i < chars.len() && chars[i].1 != '\n' {
                i += 1;
                column += 1;
            }
            continue;
        }
        if ch == '/' && next == Some('*') {
            let start_line = line;
            let start_column = column;
            i += 2;
            column += 2;
            let mut closed = false;
            while i < chars.len() {
                let c = chars[i].1;
                if c == '*' && chars.get(i + 1).map(|(_, c)| *c) == Some('/') {
                    i += 2;
                    column += 2;
                    closed = true;
                    break;
                }
                if c == '\n' {
                    line += 1;
                    column = 1;
                } else {
                    column += 1;
                }
                i += 1;
            }
            if !closed {
                return Err(ImportError::Syntax {
                    line: start_line,
                    column: start_column,
                    message: "unterminated block comment".into(),
                });
            }
            continue;
        }
        let start_line = line;
        let start_column = column;
        if ch == '"' {
            i += 1;
            column += 1;
            let mut value = String::new();
            let mut closed = false;
            while i < chars.len() {
                let c = chars[i].1;
                if c == '"' {
                    i += 1;
                    column += 1;
                    closed = true;
                    break;
                }
                if c == '\\' {
                    return Err(ImportError::Unsupported {
                        line,
                        column,
                        construct: "escaped string literals".into(),
                    });
                }
                value.push(c);
                if c == '\n' {
                    line += 1;
                    column = 1;
                } else {
                    column += 1;
                }
                i += 1;
            }
            if !closed {
                return Err(ImportError::Syntax {
                    line: start_line,
                    column: start_column,
                    message: "unterminated string literal".into(),
                });
            }
            tokens.push(Token {
                kind: TokenKind::String(value),
                line: start_line,
                column: start_column,
            });
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = byte;
            i += 1;
            column += 1;
            while i < chars.len() && (chars[i].1.is_ascii_alphanumeric() || chars[i].1 == '_') {
                i += 1;
                column += 1;
            }
            let end = if i < chars.len() {
                chars[i].0
            } else {
                source.len()
            };
            tokens.push(Token {
                kind: TokenKind::Ident(source[start..end].to_string()),
                line: start_line,
                column: start_column,
            });
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && next.is_some_and(|c| c.is_ascii_digit())) {
            let start = byte;
            i += 1;
            column += 1;
            while i < chars.len() {
                let c = chars[i].1;
                if c.is_ascii_digit() || c == '.' {
                    i += 1;
                    column += 1;
                } else if (c == 'e' || c == 'E')
                    && chars
                        .get(i + 1)
                        .is_some_and(|(_, n)| n.is_ascii_digit() || *n == '+' || *n == '-')
                {
                    i += 1;
                    column += 1;
                    if i < chars.len() && (chars[i].1 == '+' || chars[i].1 == '-') {
                        i += 1;
                        column += 1;
                    }
                } else {
                    break;
                }
            }
            let end = if i < chars.len() {
                chars[i].0
            } else {
                source.len()
            };
            tokens.push(Token {
                kind: TokenKind::Number(source[start..end].to_string()),
                line: start_line,
                column: start_column,
            });
            continue;
        }
        if "{}[](),;@+-*/>=".contains(ch) {
            tokens.push(Token {
                kind: TokenKind::Symbol(ch),
                line,
                column,
            });
            i += 1;
            column += 1;
            continue;
        }
        return Err(ImportError::Unsupported {
            line,
            column,
            construct: format!("character {ch:?}"),
        });
    }
    tokens.push(Token {
        kind: TokenKind::End,
        line,
        column,
    });
    Ok(tokens)
}

struct Register {
    indices: Vec<u32>,
    quantum: bool,
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    registers: HashMap<String, Register>,
    circuit: Circuit,
    saw_version: bool,
}

impl Parser {
    fn new(source: &str) -> Result<Self, ImportError> {
        Ok(Self {
            tokens: lex(source)?,
            pos: 0,
            registers: HashMap::new(),
            circuit: Circuit::new(0),
            saw_version: false,
        })
    }

    fn parse(mut self) -> Result<Circuit, ImportError> {
        while !matches!(self.current().kind, TokenKind::End) {
            if self.at_ident("OPENQASM") {
                self.parse_version()?;
            } else if self.at_ident("include") {
                self.parse_include()?;
            } else if self.at_ident("qubit") || self.at_ident("bit") {
                self.parse_declaration()?;
            } else if self.at_ident("barrier") {
                self.parse_barrier()?;
            } else if self.at_ident("reset") {
                self.parse_reset()?;
            } else if self.at_ident("measure") {
                self.parse_measurement_arrow()?;
            } else if self.looks_like_measurement_assignment() {
                self.parse_measurement_assignment()?;
            } else if self.at_ident("if")
                || self.at_ident("for")
                || self.at_ident("while")
                || self.at_ident("switch")
                || self.at_ident("def")
                || self.at_ident("gate")
                || self.at_ident("const")
                || self.at_ident("let")
                || self.at_ident("input")
                || self.at_ident("output")
                || self.at_ident("defcal")
                || self.at_ident("delay")
            {
                let construct = self.current_ident().unwrap_or("statement").to_string();
                return self.unsupported(&construct);
            } else {
                self.parse_gate_statement()?;
            }
        }
        self.circuit.validate()?;
        Ok(self.circuit)
    }

    fn parse_version(&mut self) -> Result<(), ImportError> {
        if self.pos != 0 {
            return self.syntax("OPENQASM version declaration must be the first statement");
        }
        self.bump();
        let version = self.expect_number()?;
        self.expect_symbol(';')?;
        if version != "3.0" {
            return self.syntax(format!("only OPENQASM 3.0 is supported, found {version}"));
        }
        if self.saw_version {
            return self.syntax("duplicate OPENQASM version declaration");
        }
        self.saw_version = true;
        Ok(())
    }

    fn parse_include(&mut self) -> Result<(), ImportError> {
        self.bump();
        let name = match self.bump().kind {
            TokenKind::String(s) => s,
            _ => return self.syntax("expected include path string"),
        };
        self.expect_symbol(';')?;
        if name != "stdgates.inc" {
            return self.unsupported(&format!("include {name:?}"));
        }
        Ok(())
    }

    fn parse_declaration(&mut self) -> Result<(), ImportError> {
        let kind = self.expect_ident()?;
        let quantum = kind == "qubit";
        let count = if self.consume_symbol('[') {
            let raw = self.expect_number()?;
            self.expect_symbol(']')?;
            let parsed = raw
                .parse::<u32>()
                .map_err(|_| self.error("register size must be a positive integer"))?;
            if parsed == 0 {
                return self.syntax("zero-length registers are not supported");
            }
            parsed
        } else {
            1
        };
        let name = self.expect_ident()?;
        self.expect_symbol(';')?;
        if self.registers.contains_key(&name) {
            return self.syntax(format!("duplicate register name {name}"));
        }
        let start = if quantum {
            self.circuit.num_qubits
        } else {
            self.circuit.num_clbits
        };
        let end = start
            .checked_add(count)
            .ok_or_else(|| self.error("register size overflows QCI index space"))?;
        let indices = (start..end).collect::<Vec<_>>();
        if quantum {
            self.circuit.num_qubits = end;
        } else {
            self.circuit.num_clbits = end;
        }
        self.registers.insert(name, Register { indices, quantum });
        Ok(())
    }

    fn parse_barrier(&mut self) -> Result<(), ImportError> {
        self.bump();
        let qubits = if self.consume_symbol(';') {
            Vec::new()
        } else {
            let operands = self.parse_operand_list()?;
            let mut expanded = Vec::new();
            for operand in operands {
                self.require_quantum(&operand)?;
                expanded.extend(operand.indices);
            }
            self.expect_symbol(';')?;
            expanded
        };
        self.circuit.operations.push(Operation::Barrier {
            qubits,
            op_id: None,
        });
        Ok(())
    }

    fn parse_reset(&mut self) -> Result<(), ImportError> {
        self.bump();
        let operand = self.parse_operand()?;
        self.expect_symbol(';')?;
        self.require_quantum(&operand)?;
        for qubit in operand.indices {
            self.circuit
                .operations
                .push(Operation::Reset { qubit, op_id: None });
        }
        Ok(())
    }

    fn parse_measurement_arrow(&mut self) -> Result<(), ImportError> {
        self.bump();
        let source = self.parse_operand()?;
        self.require_quantum(&source)?;
        if !self.consume_symbol('-') || !self.consume_symbol('>') {
            return self.unsupported("measurement without an explicit classical destination");
        }
        let target = self.parse_operand()?;
        self.require_classical(&target)?;
        self.expect_symbol(';')?;
        if source.indices.len() != 1 || target.indices.len() != 1 {
            return self.unsupported("whole-register measurement arrow assignment");
        }
        self.circuit.operations.push(Operation::Measure {
            qubit: source.indices[0],
            target: target.indices[0],
            op_id: None,
        });
        Ok(())
    }

    fn looks_like_measurement_assignment(&self) -> bool {
        let mut i = self.pos;
        if !matches!(
            self.tokens.get(i).map(|t| &t.kind),
            Some(TokenKind::Ident(_))
        ) {
            return false;
        }
        i += 1;
        if matches!(
            self.tokens.get(i).map(|t| &t.kind),
            Some(TokenKind::Symbol('['))
        ) {
            i += 1;
            if matches!(
                self.tokens.get(i).map(|t| &t.kind),
                Some(TokenKind::Number(_))
            ) {
                i += 1;
            } else {
                return false;
            }
            if !matches!(
                self.tokens.get(i).map(|t| &t.kind),
                Some(TokenKind::Symbol(']'))
            ) {
                return false;
            }
            i += 1;
        }
        matches!(
            self.tokens.get(i).map(|t| &t.kind),
            Some(TokenKind::Symbol('='))
        ) && matches!(self.tokens.get(i + 1).map(|t| &t.kind), Some(TokenKind::Ident(s)) if s == "measure")
    }

    fn parse_measurement_assignment(&mut self) -> Result<(), ImportError> {
        let target = self.parse_operand()?;
        self.require_classical(&target)?;
        self.expect_symbol('=')?;
        self.expect_ident_value("measure")?;
        let source = self.parse_operand()?;
        self.require_quantum(&source)?;
        self.expect_symbol(';')?;
        if target.indices.len() != 1 || source.indices.len() != 1 {
            return self.unsupported("whole-register measurement assignment");
        }
        self.circuit.operations.push(Operation::Measure {
            qubit: source.indices[0],
            target: target.indices[0],
            op_id: None,
        });
        Ok(())
    }

    fn parse_gate_statement(&mut self) -> Result<(), ImportError> {
        let mut modifiers: Vec<bool> = Vec::new();
        while self.at_ident("ctrl") || self.at_ident("negctrl") {
            let positive = self.at_ident("ctrl");
            self.bump();
            let count = if self.consume_symbol('(') {
                let raw = self.expect_number()?;
                self.expect_symbol(')')?;
                raw.parse::<usize>()
                    .map_err(|_| self.error("control count must be a positive integer"))?
            } else {
                1
            };
            if count == 0 {
                return self.syntax("control count must be positive");
            }
            if modifiers.len().checked_add(count).is_none_or(|n| n > 32) {
                return self.unsupported("more than 32 gate controls");
            }
            modifiers.extend(std::iter::repeat_n(positive, count));
            self.expect_symbol('@')?;
        }

        let name = self.expect_ident()?;
        let (gate, implicit_controls) = match name.as_str() {
            "id" | "i" => (Gate::I, 0),
            "x" => (Gate::X, 0),
            "cx" | "cnot" => (Gate::X, 1),
            "y" => (Gate::Y, 0),
            "z" => (Gate::Z, 0),
            "h" => (Gate::H, 0),
            "s" => (Gate::S, 0),
            "sdg" => (Gate::Sdg, 0),
            "t" => (Gate::T, 0),
            "tdg" => (Gate::Tdg, 0),
            "rx" => (Gate::Rx, 0),
            "ry" => (Gate::Ry, 0),
            "rz" => (Gate::Rz, 0),
            "cz" => (Gate::Cz, 0),
            "swap" => (Gate::Swap, 0),
            _ => return self.unsupported(&format!("gate {name}")),
        };
        if implicit_controls > 0 && !modifiers.is_empty() {
            return self.unsupported("combining cx/cnot aliases with explicit control modifiers");
        }
        if implicit_controls > 0 {
            modifiers.push(true);
        }
        let params = if self.consume_symbol('(') {
            let mut values = vec![self.parse_expression()?];
            while self.consume_symbol(',') {
                values.push(self.parse_expression()?);
            }
            self.expect_symbol(')')?;
            values
        } else {
            Vec::new()
        };
        let operands = self.parse_operand_list()?;
        self.expect_symbol(';')?;
        let expected = modifiers.len() + gate.arity();
        if operands.len() != expected {
            return self.syntax(format!(
                "{name} expects {expected} scalar operands, found {}",
                operands.len()
            ));
        }
        for operand in &operands {
            self.require_quantum(operand)?;
        }
        let width = operands.iter().map(|o| o.indices.len()).max().unwrap_or(1);
        if operands
            .iter()
            .any(|o| o.indices.len() != 1 && o.indices.len() != width)
        {
            return self
                .syntax("register operands cannot be broadcast because their widths differ");
        }
        for lane in 0..width {
            let scalar = operands
                .iter()
                .map(|o| o.indices[if o.indices.len() == 1 { 0 } else { lane }])
                .collect::<Vec<_>>();
            let controls = modifiers
                .iter()
                .enumerate()
                .map(|(i, value)| Control {
                    qubit: scalar[i],
                    value: *value,
                })
                .collect();
            let targets = scalar[modifiers.len()..].to_vec();
            let mut operation = GateOperation::new(gate, targets);
            operation.params = params
                .iter()
                .copied()
                .map(Parameter::angle_radians)
                .collect();
            operation.controls = controls;
            self.circuit.operations.push(Operation::Gate(operation));
        }
        Ok(())
    }

    fn parse_operand_list(&mut self) -> Result<Vec<Operand>, ImportError> {
        let mut operands = vec![self.parse_operand()?];
        while self.consume_symbol(',') {
            operands.push(self.parse_operand()?);
        }
        Ok(operands)
    }

    fn parse_operand(&mut self) -> Result<Operand, ImportError> {
        let name = self.expect_ident()?;
        let (quantum, register_indices) = self
            .registers
            .get(&name)
            .map(|register| (register.quantum, register.indices.clone()))
            .ok_or_else(|| self.error(format!("unknown register {name}")))?;
        let indices = if self.consume_symbol('[') {
            let raw = self.expect_number()?;
            self.expect_symbol(']')?;
            let index = raw
                .parse::<usize>()
                .map_err(|_| self.error("register index must be a non-negative integer"))?;
            let value = *register_indices
                .get(index)
                .ok_or_else(|| self.error(format!("index {index} is outside register {name}")))?;
            vec![value]
        } else {
            register_indices
        };
        Ok(Operand { indices, quantum })
    }

    fn require_quantum(&self, operand: &Operand) -> Result<(), ImportError> {
        if operand.quantum {
            Ok(())
        } else {
            self.syntax("expected a quantum register")
        }
    }

    fn require_classical(&self, operand: &Operand) -> Result<(), ImportError> {
        if !operand.quantum {
            Ok(())
        } else {
            self.syntax("expected a classical bit register")
        }
    }

    fn parse_expression(&mut self) -> Result<f64, ImportError> {
        self.parse_additive()
    }

    fn parse_additive(&mut self) -> Result<f64, ImportError> {
        let mut value = self.parse_multiplicative()?;
        loop {
            if self.consume_symbol('+') {
                value += self.parse_multiplicative()?;
            } else if self.consume_symbol('-') {
                value -= self.parse_multiplicative()?;
            } else {
                break;
            }
        }
        Ok(value)
    }

    fn parse_multiplicative(&mut self) -> Result<f64, ImportError> {
        let mut value = self.parse_unary()?;
        loop {
            if self.consume_symbol('*') {
                value *= self.parse_unary()?;
            } else if self.consume_symbol('/') {
                let divisor = self.parse_unary()?;
                if divisor == 0.0 {
                    return self.syntax("division by zero in constant expression");
                }
                value /= divisor;
            } else {
                break;
            }
        }
        if !value.is_finite() {
            return self.syntax("rotation parameter must be finite");
        }
        Ok(value)
    }

    fn parse_unary(&mut self) -> Result<f64, ImportError> {
        if self.consume_symbol('+') {
            self.parse_unary()
        } else if self.consume_symbol('-') {
            Ok(-self.parse_unary()?)
        } else if self.consume_symbol('(') {
            let value = self.parse_expression()?;
            self.expect_symbol(')')?;
            Ok(value)
        } else {
            match self.bump().kind {
                TokenKind::Number(raw) => raw
                    .parse::<f64>()
                    .map_err(|_| self.error("invalid numeric literal")),
                TokenKind::Ident(name) if name == "pi" => Ok(std::f64::consts::PI),
                TokenKind::Ident(name) => {
                    self.unsupported(&format!("non-constant expression identifier {name}"))
                }
                _ => self.syntax("expected a numeric constant expression"),
            }
        }
    }

    fn current(&self) -> &Token {
        &self.tokens[self.pos]
    }

    fn bump(&mut self) -> Token {
        let token = self.tokens[self.pos].clone();
        if !matches!(token.kind, TokenKind::End) {
            self.pos += 1;
        }
        token
    }

    fn current_ident(&self) -> Option<&str> {
        match &self.current().kind {
            TokenKind::Ident(value) => Some(value),
            _ => None,
        }
    }

    fn at_ident(&self, expected: &str) -> bool {
        self.current_ident() == Some(expected)
    }

    fn expect_ident(&mut self) -> Result<String, ImportError> {
        match self.bump().kind {
            TokenKind::Ident(value) => Ok(value),
            _ => self.syntax("expected identifier"),
        }
    }

    fn expect_ident_value(&mut self, expected: &str) -> Result<(), ImportError> {
        let actual = self.expect_ident()?;
        if actual == expected {
            Ok(())
        } else {
            self.syntax(format!("expected {expected}, found {actual}"))
        }
    }

    fn expect_number(&mut self) -> Result<String, ImportError> {
        match self.bump().kind {
            TokenKind::Number(value) => Ok(value),
            _ => self.syntax("expected numeric literal"),
        }
    }

    fn consume_symbol(&mut self, expected: char) -> bool {
        if matches!(self.current().kind, TokenKind::Symbol(ch) if ch == expected) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect_symbol(&mut self, expected: char) -> Result<(), ImportError> {
        if self.consume_symbol(expected) {
            Ok(())
        } else {
            self.syntax(format!("expected '{expected}'"))
        }
    }

    fn syntax<T>(&self, message: impl Into<String>) -> Result<T, ImportError> {
        Err(self.error(message))
    }

    fn unsupported<T>(&self, construct: &str) -> Result<T, ImportError> {
        let token = self.current();
        Err(ImportError::Unsupported {
            line: token.line,
            column: token.column,
            construct: construct.into(),
        })
    }

    fn error(&self, message: impl Into<String>) -> ImportError {
        let token = self.current();
        ImportError::Syntax {
            line: token.line,
            column: token.column,
            message: message.into(),
        }
    }
}

struct Operand {
    indices: Vec<u32>,
    quantum: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_structured_classical_control_without_lossy_export() {
        let mut circuit = Circuit::new(1);
        circuit.num_clbits = 1;
        circuit
            .required_features
            .push("dynamic.classical_if".into());
        let then_block = circuit.add_block(vec![Operation::Gate(quosep_qci::GateOperation::new(
            Gate::X,
            vec![0],
        ))]);
        circuit.operations.push(Operation::IfElse {
            condition: quosep_qci::ClassicalExpression::bit(0),
            then_block,
            else_block: None,
            op_id: None,
        });
        assert!(matches!(
            to_openqasm(&circuit),
            Err(ExportError::UnsupportedFeatures(features))
                if features == "dynamic.classical_if"
        ));
    }

    #[test]
    fn round_trips_all_qci_operation_kinds() {
        let source = r#"
            OPENQASM 3.0;
            include "stdgates.inc";
            qubit[3] q;
            bit[2] c;
            h q[0];
            ctrl @ x q[0], q[1];
            negctrl @ rz(pi / 2) q[1], q[2];
            cz q[0], q[2];
            swap q[1], q[2];
            c[0] = measure q[2];
            reset q[2];
            barrier q[0], q[2];
            barrier;
        "#;
        let circuit = from_openqasm(source).unwrap();
        assert_eq!(circuit.num_qubits, 3);
        assert_eq!(circuit.num_clbits, 2);
        assert_eq!(circuit.operations.len(), 9);
        let emitted = to_openqasm(&circuit).unwrap();
        let imported = from_openqasm(&emitted).unwrap();
        assert_eq!(circuit, imported);
    }

    #[test]
    fn imports_openqasm_measurement_arrow_assignment() {
        let circuit = from_openqasm("OPENQASM 3.0; qubit q; bit c; h q; measure q -> c;").unwrap();
        assert!(matches!(
            circuit.operations.last(),
            Some(Operation::Measure {
                qubit: 0,
                target: 0,
                ..
            })
        ));
    }

    #[test]
    fn broadcasts_register_operands() {
        let circuit = from_openqasm("OPENQASM 3.0; qubit[2] q; h q; cx q[0], q[1];").unwrap();
        assert_eq!(circuit.operations.len(), 3);
    }

    #[test]
    fn parses_constant_angle_arithmetic() {
        let circuit = from_openqasm("OPENQASM 3.0; qubit q; rz(2 * pi / 3) q;").unwrap();
        let Operation::Gate(gate) = &circuit.operations[0] else {
            panic!("expected gate")
        };
        assert!((gate.params[0].value - 2.0 * std::f64::consts::PI / 3.0).abs() < 1e-14);
    }

    #[test]
    fn rejects_dynamic_control_flow_instead_of_dropping_it() {
        let error = from_openqasm("OPENQASM 3.0; qubit q; bit c; if (c[0]) { x q; }").unwrap_err();
        assert!(matches!(error, ImportError::Unsupported { .. }));
    }

    #[test]
    fn rejects_unknown_includes_and_symbolic_parameters() {
        assert!(matches!(
            from_openqasm("OPENQASM 3.0; include \"custom.inc\";"),
            Err(ImportError::Unsupported { .. })
        ));
        assert!(matches!(
            from_openqasm("OPENQASM 3.0; qubit q; input angle theta; rx(theta) q;"),
            Err(ImportError::Unsupported { .. })
        ));
    }

    #[test]
    fn exporter_rejects_feature_metadata() {
        let mut circuit = Circuit::new(1);
        circuit
            .required_features
            .push("dynamic.classical_if".into());
        assert!(matches!(
            to_openqasm(&circuit),
            Err(ExportError::UnsupportedFeatures(_))
        ));
    }
}
