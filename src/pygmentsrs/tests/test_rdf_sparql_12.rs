use pygmentsrs::lexers::registry::get_lexer_by_name;
use pygmentsrs::token::{
    TokenType, GENERIC_EMPH, KEYWORD, NAME_FUNCTION, NAME_NAMESPACE, NAME_TAG, OPERATOR,
    PUNCTUATION,
};

fn lex(alias: &str, src: &str) -> Vec<(TokenType, String)> {
    let lexer = get_lexer_by_name(alias).expect("lexer should exist");
    lexer.get_tokens(src)
}

fn assert_no_errors(tokens: &[(TokenType, String)]) {
    let errors: Vec<_> = tokens
        .iter()
        .filter(|(t, _)| t.repr() == "Token.Error")
        .collect();
    assert!(errors.is_empty(), "unexpected Token.Error: {errors:?}");
}

#[test]
fn turtle_rdf12_constructs() {
    let src = r#"@version "1.2" .
VERSION '1.2'
@prefix ex: <http://example.org/> .
@prefix version: <http://example.org/v/> .

version:v1 a ex:Release .
<< ex:alice ex:knows ex:bob ~ ex:r1 >> ex:certainty 0.9 .
ex:r2 ex:reifies <<( ex:alice ex:knows ex:bob )>> .
ex:alice ex:knows ex:bob {| ex:source ex:doc ; ex:label "مرحبا"@ar--rtl |} .
"#;

    let tokens = lex("turtle", src);
    assert_no_errors(&tokens);

    assert!(tokens.contains(&(KEYWORD, "@version".to_string())));
    assert!(tokens.contains(&(KEYWORD, "VERSION".to_string())));
    assert!(tokens.contains(&(NAME_NAMESPACE, "version".to_string())));
    assert!(tokens.contains(&(NAME_TAG, "v1".to_string())));
    assert!(tokens.contains(&(PUNCTUATION, "<<".to_string())));
    assert!(tokens.contains(&(PUNCTUATION, ">>".to_string())));
    assert!(tokens.contains(&(PUNCTUATION, "<<(".to_string())));
    assert!(tokens.contains(&(PUNCTUATION, ")>>".to_string())));
    assert!(tokens.contains(&(PUNCTUATION, "{|".to_string())));
    assert!(tokens.contains(&(PUNCTUATION, "|}".to_string())));
    assert!(tokens.contains(&(PUNCTUATION, "~".to_string())));
    assert!(tokens.contains(&(OPERATOR, "@".to_string())));
    assert!(tokens.contains(&(GENERIC_EMPH, "ar--rtl".to_string())));
}

#[test]
fn sparql_12_constructs() {
    let src = r#"VERSION "1.2"
PREFIX ex: <http://example.org/>
SELECT (TRIPLE(?s, ?p, ?o) AS ?t)
       (isTRIPLE(?t) AS ?it)
       (SUBJECT(?t) AS ?sub)
       (PREDICATE(?t) AS ?pred)
       (OBJECT(?t) AS ?obj)
       (LANGDIR(?lit) AS ?dir)
       (STRLANGDIR("hi", "en", "ltr") AS ?dl)
WHERE {
  << ?s ?p ?o ~ ?r >> ex:source ?src .
  ?r2 ex:reifies <<( ?s ?p ?o )>> .
  ?s ?p ?o {| ex:weight ?w |} .
  FILTER(hasLANG(?lit) && hasLANGDIR(?lit) && ?lit = "hello"@en-US--ltr && ?w < 10)
}
"#;

    let tokens = lex("sparql", src);
    assert_no_errors(&tokens);

    assert!(tokens.contains(&(KEYWORD, "VERSION".to_string())));
    for func in [
        "TRIPLE",
        "isTRIPLE",
        "SUBJECT",
        "PREDICATE",
        "OBJECT",
        "LANGDIR",
        "STRLANGDIR",
        "hasLANG",
        "hasLANGDIR",
        "en-US--ltr",
    ] {
        assert!(
            tokens.contains(&(NAME_FUNCTION, func.to_string())),
            "missing Name.Function token for {func}"
        );
    }
    for delim in ["<<", ">>", "<<(", ")>>", "{|", "|}", "~"] {
        assert!(
            tokens.contains(&(PUNCTUATION, delim.to_string())),
            "missing Punctuation token for {delim}"
        );
    }
    assert!(tokens.contains(&(OPERATOR, "<".to_string())));
}
