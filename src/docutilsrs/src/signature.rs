pub(crate) struct CppSignatureText {
    pub text: String,
    pub removed_prefix: usize,
    pub insertion_point: usize,
    pub inserted_len: usize,
}

pub(crate) fn cpp_signature_text(sig_text: &str) -> CppSignatureText {
    let unchanged = || CppSignatureText {
        text: sig_text.to_string(),
        removed_prefix: 0,
        insertion_point: 0,
        inserted_len: 0,
    };
    let Some(space) = sig_text.find(' ') else {
        return unchanged();
    };
    let directive = &sig_text[..space];
    let prefix_len = space + 1;
    let rest = &sig_text[prefix_len..];

    if matches!(directive, "cpp:class" | "cpp:struct")
        && let Some(close) = template_parameters_end(rest)
    {
        let keyword = directive.strip_prefix("cpp:").unwrap_or_default();
        let suffix = &rest[close + 1..];
        let insertion =
            if suffix.chars().next().is_some_and(char::is_whitespace) || suffix.is_empty() {
                format!(" {keyword}")
            } else {
                format!(" {keyword} ")
            };
        let insertion_point = prefix_len + close + 1;
        let mut text = String::with_capacity(rest.len() + insertion.len());
        text.push_str(&rest[..=close]);
        text.push_str(&insertion);
        text.push_str(suffix);
        return CppSignatureText {
            text,
            removed_prefix: prefix_len,
            insertion_point,
            inserted_len: insertion.len(),
        };
    }

    if directive == "cpp:concept" {
        if let Some(close) = template_parameters_end(rest) {
            let insertion_point = prefix_len + close + 1;
            let mut text = String::with_capacity(rest.len() + " concept".len());
            text.push_str(&rest[..=close]);
            text.push_str(" concept");
            text.push_str(&rest[close + 1..]);
            return CppSignatureText {
                text,
                removed_prefix: prefix_len,
                insertion_point,
                inserted_len: " concept".len(),
            };
        }
        let replacement = "concept ";
        return CppSignatureText {
            text: format!("{replacement}{rest}"),
            removed_prefix: prefix_len,
            insertion_point: prefix_len,
            inserted_len: replacement.len(),
        };
    }

    let replacement = match directive {
        "cpp:class" => "class ",
        "cpp:struct" => "struct ",
        "cpp:union" => "union ",
        "cpp:enum" => "enum ",
        "cpp:enum-class" => "enum class ",
        "cpp:enum-struct" => "enum struct ",
        "cpp:namespace" => "namespace ",
        "cpp:function" | "cpp:member" | "cpp:var" | "cpp:type" | "cpp:enumerator" => "",
        _ => return unchanged(),
    };
    CppSignatureText {
        text: format!("{replacement}{rest}"),
        removed_prefix: prefix_len,
        insertion_point: prefix_len,
        inserted_len: replacement.len(),
    }
}

fn template_parameters_end(signature: &str) -> Option<usize> {
    let open = signature.find('<')?;
    if signature[..open].trim() != "template" {
        return None;
    }
    let mut depth = 0usize;
    for (offset, character) in signature[open..].char_indices() {
        match character {
            '<' => depth += 1,
            '>' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}
