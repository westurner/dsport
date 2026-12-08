pub(crate) fn cpp_signature_text(sig_text: &str) -> (String, usize, usize) {
    let Some(space) = sig_text.find(' ') else {
        return (sig_text.to_string(), 0, 0);
    };
    let directive = &sig_text[..space];
    let replacement = match directive {
        "cpp:class" => Some("class "),
        "cpp:struct" => Some("struct "),
        "cpp:union" => Some("union "),
        "cpp:enum" => Some("enum "),
        "cpp:enum-class" => Some("enum class "),
        "cpp:enum-struct" => Some("enum struct "),
        "cpp:namespace" => Some("namespace "),
        "cpp:function" | "cpp:member" | "cpp:var" | "cpp:type" | "cpp:enumerator"
        | "cpp:concept" => Some(""),
        _ => None,
    };
    let Some(replacement) = replacement else {
        return (sig_text.to_string(), 0, 0);
    };
    (
        format!("{replacement}{}", &sig_text[space + 1..]),
        space + 1,
        replacement.len(),
    )
}
