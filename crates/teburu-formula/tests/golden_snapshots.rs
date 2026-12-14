//! Golden AST snapshot test for the synthetic formula corpus.

use teburu_formula::parse_formula;

#[test]
fn formula_corpus_ast_snapshots_match() {
    let corpus = include_str!("corpus/formulas.txt");
    let expected = include_str!("corpus/ast_snapshots.txt");
    let mut actual = String::new();
    for (index, line) in corpus.lines().enumerate() {
        let text = line.trim_end();
        if text.is_empty() {
            continue;
        }
        let formula = parse_formula(text)
            .unwrap_or_else(|error| panic!("corpus line {} {text:?}: {error}", index + 1));
        actual.push_str(&format!("=== {text} ===\n{:#?}\n", formula.expr()));
    }
    assert_eq!(
        actual, expected,
        "AST snapshot drift; regenerate tests/corpus/ast_snapshots.txt after intentional parser changes"
    );
}
