"""Tests for RDF 1.2 (RDF-star) and SPARQL 1.2 (SPARQL-star) support in
the generated ``turtle`` and ``sparql`` lexers and in ``tools/gen_lexer.py``.
"""

from __future__ import annotations

import importlib
import sys
from pathlib import Path

import pytest

pytest.importorskip("pygments")
import pygmentsrs


TOOLS_DIR = Path(__file__).resolve().parents[1] / "tools"


def _lex_native(alias: str, src: str) -> list[tuple[str, str]]:
    pairs = pygmentsrs.lex(alias, src, backend="rust")
    assert pairs is not None, f"{alias} should be a native pygmentsrs alias"
    return list(pairs)


def _lex_python(alias: str, src: str) -> list[tuple[str, str]]:
    pairs = pygmentsrs.lex(alias, src, backend="python")
    assert pairs is not None, f"{alias} should be a python pygments alias"
    return list(pairs)


def _assert_no_errors(pairs: list[tuple[str, str]]) -> None:
    errors = [(t, v) for t, v in pairs if t == "Token.Error"]
    assert not errors, f"Unexpected Token.Error tokens: {errors}"


def test_turtle_and_sparql_12_python_rust_parity() -> None:
    turtle_src = (
        '@version "1.2" .\n'
        'VERSION \'1.2\'\n'
        '@prefix ex: <http://example.org/> .\n'
        '<< ex:a ex:b ex:c ~ ex:r >> ex:source ex:doc .\n'
        'ex:r2 ex:reifies <<( ex:a ex:b "مرحبا"@ar--rtl )>> .\n'
        'ex:a ex:b ex:c {| ex:weight 1 |} .\n'
    )
    sparql_src = (
        'VERSION "1.2"\n'
        'PREFIX ex: <http://example.org/>\n'
        'SELECT (TRIPLE(?s, ?p, ?o) AS ?t) (isTRIPLE(?t) AS ?it)\n'
        '       (SUBJECT(?t) AS ?sub) (PREDICATE(?t) AS ?pred) (OBJECT(?t) AS ?obj)\n'
        '       (LANGDIR(?l) AS ?d) (STRLANGDIR("hi", "en", "ltr") AS ?dl)\n'
        'WHERE {\n'
        '  << ?s ?p ?o ~ ?r >> ex:source ?src .\n'
        '  ?r2 ex:reifies <<( ?s ?p ?o )>> .\n'
        '  ?s ?p ?o {| ex:weight ?w |} .\n'
        '  FILTER(hasLANG(?l) && hasLANGDIR(?l) && ?l = "مرحبا"@ar--rtl)\n'
        '}\n'
    )
    assert _lex_native("turtle", turtle_src) == _lex_python("turtle", turtle_src)
    assert _lex_native("sparql", sparql_src) == _lex_python("sparql", sparql_src)


# ---------------------------------------------------------------------------
# RDF 1.2 / Turtle 1.2 tests
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    "src,expected_kw",
    [
        ('@version "1.2" .\n', "@version"),
        ("VERSION '1.2'\n", "VERSION"),
        ('version "1.2"\n', "version"),
    ],
)
def test_turtle_12_version_directive(src: str, expected_kw: str) -> None:
    pairs = _lex_native("turtle", src)
    _assert_no_errors(pairs)
    assert ("Token.Keyword", expected_kw) in pairs
    assert ("Token.Literal.String", "1.2") in pairs


def test_turtle_12_version_prefixed_name_not_keyword() -> None:
    src = "@prefix version: <http://example.org/> .\nversion:item a :Thing .\n"
    pairs = _lex_native("turtle", src)
    _assert_no_errors(pairs)
    assert ("Token.Name.Namespace", "version") in pairs
    assert ("Token.Name.Tag", "item") in pairs
    assert ("Token.Keyword", "version") not in pairs


def test_turtle_12_reified_triples_and_reifiers() -> None:
    src = (
        "<< :alice :knows :bob >> :certainty 0.9 .\n"
        "<< :alice :knows :bob ~ :r1 >> :source <http://example.org/> .\n"
        "<< :alice :knows :bob ~ >> :note 'anon reifier' .\n"
        "<< << :a :b :c >> :d :e >> :f :g .\n"
        "<<<http://ex/s> <http://ex/p> <http://ex/o>>> .\n"
    )
    pairs = _lex_native("turtle", src)
    _assert_no_errors(pairs)
    puncts = [v for t, v in pairs if t == "Token.Punctuation"]
    assert puncts.count("<<") == 6
    assert puncts.count(">>") == 6
    assert puncts.count("~") == 2
    assert ("Token.Name.Variable", "<http://ex/s>") in pairs
    assert ("Token.Name.Variable", "<http://ex/o>") in pairs


def test_turtle_12_triple_terms() -> None:
    src = (
        ":r rdf:reifies <<( :alice :knows :bob )>> .\n"
        ":r2 rdf:reifies <<( :a :b <<( :c :d :e )>> )>> .\n"
        '<<(:a :b "hi"@en--ltr)>> .\n'
    )
    pairs = _lex_native("turtle", src)
    _assert_no_errors(pairs)
    puncts = [v for t, v in pairs if t == "Token.Punctuation"]
    assert puncts.count("<<(") == 4
    assert puncts.count(")>>") == 4


def test_turtle_12_annotations() -> None:
    src = (
        ":alice :knows :bob {| :source :doc ; :year 2024 |} .\n"
        ":alice :knows :bob ~ :r2 {| :weight 1 {| :unit :score |} |} .\n"
    )
    pairs = _lex_native("turtle", src)
    _assert_no_errors(pairs)
    puncts = [v for t, v in pairs if t == "Token.Punctuation"]
    assert puncts.count("{|") == 3
    assert puncts.count("|}") == 3
    assert "~" in puncts


def test_turtle_12_directional_language_tags() -> None:
    src = (
        ':s :p "مرحبا"@ar--rtl ,\n'
        "      'hello'@en-US--ltr ,\n"
        '      """long"""@he--rtl ,\n'
        "      '''long'''@fr--ltr .\n"
    )
    pairs = _lex_native("turtle", src)
    _assert_no_errors(pairs)
    emphs = [v for t, v in pairs if t == "Token.Generic.Emph"]
    assert emphs == ["ar--rtl", "en-US--ltr", "he--rtl", "fr--ltr"]


# ---------------------------------------------------------------------------
# SPARQL 1.2 / SPARQL-star tests
# ---------------------------------------------------------------------------


def test_sparql_12_version_directive_and_prefix() -> None:
    src = (
        'VERSION "1.2"\n'
        "version '1.2'\n"
        "PREFIX version: <http://example.org/>\n"
        "SELECT ?s WHERE { ?s version:p ?o }\n"
    )
    pairs = _lex_native("sparql", src)
    _assert_no_errors(pairs)
    assert ("Token.Keyword", "VERSION") in pairs
    assert ("Token.Keyword", "version") in pairs
    assert ("Token.Name.Namespace", "version") in pairs
    assert ("Token.Name.Tag", "p") in pairs


def test_sparql_12_reified_triples_triple_terms_and_annotations() -> None:
    src = (
        "PREFIX ex: <http://example.org/>\n"
        "SELECT ?s ?src ?w WHERE {\n"
        "  << ?s ex:knows ?o ~ ?r >> ex:source ?src .\n"
        "  ?r2 ex:reifies <<( ?s ex:knows ?o )>> .\n"
        "  ?s ex:knows ?o {| ex:weight ?w |} .\n"
        "  VALUES ?t { <<( ex:a ex:b ex:c )>> }\n"
        "}\n"
    )
    pairs = _lex_native("sparql", src)
    _assert_no_errors(pairs)
    puncts = [v for t, v in pairs if t == "Token.Punctuation"]
    assert "<<" in puncts
    assert ">>" in puncts
    assert "<<(" in puncts
    assert ")>>" in puncts
    assert "{|" in puncts
    assert "|}" in puncts
    assert "~" in puncts


def test_sparql_12_builtin_functions() -> None:
    src = (
        "SELECT (TRIPLE(?s, ?p, ?o) AS ?t)\n"
        "       (isTRIPLE(?t) AS ?it)\n"
        "       (SUBJECT(?t) AS ?sub)\n"
        "       (PREDICATE(?t) AS ?pred)\n"
        "       (OBJECT(?t) AS ?obj)\n"
        "       (LANGDIR(?lit) AS ?d)\n"
        '       (STRLANGDIR("hi", "en", "ltr") AS ?l)\n'
        "       (hasLANG(?lit) AS ?hl)\n"
        "       (hasLANGDIR(?lit) AS ?hld)\n"
        "WHERE {\n"
        "  ?s ex:triple ?o .\n"
        "  FILTER(istriple(?t) && langdir(?lit) = 'ltr')\n"
        "}\n"
    )
    pairs = _lex_native("sparql", src)
    _assert_no_errors(pairs)
    funcs = [v for t, v in pairs if t == "Token.Name.Function"]
    for expected in (
        "TRIPLE",
        "isTRIPLE",
        "SUBJECT",
        "PREDICATE",
        "OBJECT",
        "LANGDIR",
        "STRLANGDIR",
        "hasLANG",
        "hasLANGDIR",
        "istriple",
        "langdir",
    ):
        assert expected in funcs, f"Missing built-in function token {expected!r}"
    # Prefixed name ex:triple must remain Name.Tag, not Name.Function
    assert ("Token.Name.Tag", "triple") in pairs


def test_sparql_12_directional_language_tags() -> None:
    src = (
        "SELECT ?s ?p ?o WHERE {\n"
        '  ?s ?p "مرحبا"@ar--rtl .\n'
        "  ?s ?p 'hello'@en-US--ltr .\n"
        "}\n"
    )
    pairs = _lex_native("sparql", src)
    _assert_no_errors(pairs)
    funcs = [v for t, v in pairs if t == "Token.Name.Function"]
    assert funcs == ["ar--rtl", "en-US--ltr"]


def test_sparql_11_operators_preserved() -> None:
    src = "SELECT * WHERE { FILTER(?a < 10 && ?b <= 20 && ?c > 1 && ?d >= 2 || ?e != 0) }\n"
    pairs = _lex_native("sparql", src)
    _assert_no_errors(pairs)
    ops = [v for t, v in pairs if t == "Token.Operator"]
    assert ops == ["*", "<", "&&", "<=", "&&", ">", "&&", ">=", "||", "!="]


# ---------------------------------------------------------------------------
# Generator verification
# ---------------------------------------------------------------------------


def test_gen_lexer_emits_rdf12_and_sparql12_rules() -> None:
    sys.path.insert(0, str(TOOLS_DIR))
    try:
        gen_lexer = importlib.import_module("gen_lexer")
        turtle_src = gen_lexer.transpile("pygments.lexers.rdf", "TurtleLexer", "turtle")
        sparql_src = gen_lexer.transpile("pygments.lexers.rdf", "SparqlLexer", "sparql")
    finally:
        if str(TOOLS_DIR) in sys.path:
            sys.path.remove(str(TOOLS_DIR))

    assert "@version" in turtle_src
    assert r"<<\(" in turtle_src
    assert r"--[a-zA-Z]+" in turtle_src

    assert r"version(?!:)" in sparql_src
    assert r"langdir|strlangdir|haslang|haslangdir|istriple|triple|subject|predicate|object" in sparql_src
    assert r"<<\(" in sparql_src
    assert r"--[a-zA-Z]+" in sparql_src
