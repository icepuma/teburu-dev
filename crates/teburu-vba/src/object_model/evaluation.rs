use super::{CellAddr, CellValue, ExcelError, HostError, MemoryWorkbook, WorkbookHost};

struct SimpleExprParser<'a> {
    chars: Vec<char>,
    position: usize,
    workbook: &'a MemoryWorkbook,
}

impl SimpleExprParser<'_> {
    fn skip_ws(&mut self) {
        while self
            .chars
            .get(self.position)
            .is_some_and(|ch| ch.is_whitespace())
        {
            self.position += 1;
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.skip_ws();
        self.chars.get(self.position).copied()
    }

    fn consume(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn parse_expr(&mut self) -> Option<CellValue> {
        let mut left = self.parse_term()?;
        loop {
            match self.peek() {
                Some('+') => {
                    self.position += 1;
                    let right = self.parse_term()?;
                    left = numeric_binary(left, right, |a, b| a + b)?;
                }
                Some('-') => {
                    self.position += 1;
                    let right = self.parse_term()?;
                    left = numeric_binary(left, right, |a, b| a - b)?;
                }
                _ => break,
            }
        }
        Some(left)
    }

    fn parse_term(&mut self) -> Option<CellValue> {
        let mut left = self.parse_factor()?;
        loop {
            match self.peek() {
                Some('*') => {
                    self.position += 1;
                    let right = self.parse_factor()?;
                    left = numeric_binary(left, right, |a, b| a * b)?;
                }
                Some('/') => {
                    self.position += 1;
                    let right = self.parse_factor()?;
                    if matches!(right, CellValue::Number(value) if value == 0.0) {
                        left = CellValue::Error(ExcelError::Div0);
                    } else {
                        left = numeric_binary(left, right, |a, b| a / b)?;
                    }
                }
                _ => break,
            }
        }
        Some(left)
    }

    fn parse_factor(&mut self) -> Option<CellValue> {
        match self.peek()? {
            '-' => {
                self.position += 1;
                let value = self.parse_factor()?;
                match value {
                    CellValue::Number(number) => CellValue::number(-number).ok(),
                    _ => Some(CellValue::Error(ExcelError::Value)),
                }
            }
            '+' => {
                self.position += 1;
                self.parse_factor()
            }
            '(' => {
                self.position += 1;
                let value = self.parse_expr()?;
                if !self.consume(')') {
                    return None;
                }
                Some(value)
            }
            '"' => {
                self.position += 1;
                let mut text = String::new();
                while let Some(ch) = self.chars.get(self.position).copied() {
                    self.position += 1;
                    if ch == '"' {
                        break;
                    }
                    text.push(ch);
                }
                Some(CellValue::Text(text))
            }
            ch if ch.is_ascii_digit() || ch == '.' => {
                let start = self.position;
                while self
                    .chars
                    .get(self.position)
                    .is_some_and(|c| c.is_ascii_digit() || *c == '.')
                {
                    self.position += 1;
                }
                let text: String = self.chars[start..self.position].iter().collect();
                let number: f64 = text.parse().ok()?;
                CellValue::number(number).ok()
            }
            ch if ch.is_ascii_alphabetic() || ch == '$' => {
                let start = self.position;
                while self
                    .chars
                    .get(self.position)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '$' || *c == '_')
                {
                    self.position += 1;
                }
                let word: String = self.chars[start..self.position].iter().collect();
                let upper = word.to_ascii_uppercase();
                if upper == "TRUE" {
                    return Some(CellValue::Bool(true));
                }
                if upper == "FALSE" {
                    return Some(CellValue::Bool(false));
                }
                if let Ok(addr) = CellAddr::parse_a1(&word) {
                    return Some(
                        self.workbook
                            .active_sheet_name()
                            .and_then(|sheet| self.workbook.cell(&sheet, addr).ok().flatten())
                            .map_or(CellValue::Empty, |cell| cell.value),
                    );
                }
                Some(CellValue::Error(ExcelError::Name))
            }
            _ => None,
        }
    }
}

pub(super) fn simple_evaluate(workbook: &MemoryWorkbook, body: &str) -> CellValue {
    if body.is_empty() {
        return CellValue::Empty;
    }
    let trimmed = body.trim_start();
    if (trimmed.starts_with('"') || trimmed.starts_with('\''))
        && let Some(value) = parse_simple_literal(trimmed)
    {
        return value;
    }
    let mut parser = SimpleExprParser {
        chars: body.chars().collect(),
        position: 0,
        workbook,
    };
    match parser.parse_expr() {
        Some(value) => value,
        None => CellValue::Error(ExcelError::Name),
    }
}

fn parse_simple_literal(body: &str) -> Option<CellValue> {
    if let Ok(number) = body.parse::<f64>() {
        return CellValue::number(number).ok();
    }
    let upper = body.to_ascii_uppercase();
    if upper == "TRUE" {
        return Some(CellValue::Bool(true));
    }
    if upper == "FALSE" {
        return Some(CellValue::Bool(false));
    }
    if let Some(rest) = body.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return Some(CellValue::Text(rest.to_string()));
    }
    if let Ok(error) = ExcelError::parse(&upper) {
        return Some(CellValue::Error(error));
    }
    None
}

fn numeric_binary(
    left: CellValue,
    right: CellValue,
    operation: impl FnOnce(f64, f64) -> f64,
) -> Option<CellValue> {
    let (CellValue::Number(a), CellValue::Number(b)) = (left, right) else {
        return Some(CellValue::Error(ExcelError::Value));
    };
    CellValue::number(operation(a, b)).ok()
}

pub(super) fn simple_worksheet_function(
    name: &str,
    args: &[CellValue],
) -> Result<CellValue, HostError> {
    let numbers = || -> Vec<f64> {
        args.iter()
            .filter_map(|value| match value {
                CellValue::Number(number) => Some(*number),
                CellValue::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
                _ => None,
            })
            .collect()
    };
    match name {
        "SUM" => {
            let total: f64 = numbers().iter().sum();
            Ok(CellValue::number(total).unwrap_or(CellValue::Error(ExcelError::Num)))
        }
        "AVERAGE" => {
            let values = numbers();
            if values.is_empty() {
                return Ok(CellValue::Error(ExcelError::Div0));
            }
            let total: f64 = values.iter().sum();
            Ok(CellValue::number(total / values.len() as f64)
                .unwrap_or(CellValue::Error(ExcelError::Num)))
        }
        "MIN" => {
            let values = numbers();
            Ok(
                CellValue::number(values.iter().copied().fold(f64::INFINITY, f64::min))
                    .unwrap_or(CellValue::Empty),
            )
        }
        "MAX" => {
            let values = numbers();
            Ok(
                CellValue::number(values.iter().copied().fold(f64::NEG_INFINITY, f64::max))
                    .unwrap_or(CellValue::Empty),
            )
        }
        "COUNT" => Ok(CellValue::Number(numbers().len() as f64)),
        "ABS" => match args.first() {
            Some(CellValue::Number(value)) => {
                Ok(CellValue::number(value.abs()).unwrap_or(CellValue::Error(ExcelError::Num)))
            }
            _ => Ok(CellValue::Error(ExcelError::Value)),
        },
        "LEN" => match args.first() {
            Some(CellValue::Text(text)) => Ok(CellValue::Number(text.chars().count() as f64)),
            _ => Ok(CellValue::Error(ExcelError::Value)),
        },
        "UPPER" => match args.first() {
            Some(CellValue::Text(text)) => Ok(CellValue::Text(text.to_uppercase())),
            _ => Ok(CellValue::Error(ExcelError::Value)),
        },
        "LOWER" => match args.first() {
            Some(CellValue::Text(text)) => Ok(CellValue::Text(text.to_lowercase())),
            _ => Ok(CellValue::Error(ExcelError::Value)),
        },
        _ => Err(HostError::Unsupported(format!(
            "worksheet function '{name}' is not available in the deterministic bridge"
        ))),
    }
}
