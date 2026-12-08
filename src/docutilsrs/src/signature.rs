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

    if directive == "cpp:type" {
        return cpp_type_signature(prefix_len, rest);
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
    let displayed_rest = if directive == "cpp:union" && rest == "@data" {
        "[anonymous]"
    } else {
        rest
    };
    CppSignatureText {
        text: format!("{replacement}{displayed_rest}"),
        removed_prefix: prefix_len,
        insertion_point: prefix_len,
        inserted_len: replacement.len(),
    }
}

fn cpp_type_signature(prefix_len: usize, rest: &str) -> CppSignatureText {
    let template_end = template_parameters_end(rest);
    let declaration = template_end
        .map_or(rest, |end| &rest[end + 1..])
        .trim_start();
    if ["typedef ", "using ", "type "]
        .iter()
        .any(|keyword| declaration.starts_with(keyword))
    {
        return CppSignatureText {
            text: rest.to_string(),
            removed_prefix: prefix_len,
            insertion_point: prefix_len,
            inserted_len: 0,
        };
    }

    let keyword = if contains_top_level_equal(declaration) {
        "using"
    } else if has_top_level_whitespace(declaration) {
        "typedef"
    } else {
        "type"
    };
    if let Some(template_end) = template_end {
        let suffix = &rest[template_end + 1..];
        let insertion =
            if suffix.chars().next().is_some_and(char::is_whitespace) || suffix.is_empty() {
                format!(" {keyword}")
            } else {
                format!(" {keyword} ")
            };
        let mut text = String::with_capacity(rest.len() + insertion.len());
        text.push_str(&rest[..=template_end]);
        text.push_str(&insertion);
        text.push_str(suffix);
        CppSignatureText {
            text,
            removed_prefix: prefix_len,
            insertion_point: prefix_len + template_end + 1,
            inserted_len: insertion.len(),
        }
    } else {
        let insertion = format!("{keyword} ");
        CppSignatureText {
            text: format!("{insertion}{rest}"),
            removed_prefix: prefix_len,
            insertion_point: prefix_len,
            inserted_len: insertion.len(),
        }
    }
}

fn contains_top_level_equal(source: &str) -> bool {
    let (mut angle, mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize, 0usize);
    for character in source.chars() {
        if character == '=' && angle == 0 && paren == 0 && bracket == 0 && brace == 0 {
            return true;
        }
        match character {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            '{' => brace += 1,
            '}' => brace = brace.saturating_sub(1),
            _ => {}
        }
    }
    false
}

fn has_top_level_whitespace(source: &str) -> bool {
    let (mut angle, mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize, 0usize);
    for character in source.chars() {
        if character.is_whitespace() && angle == 0 && paren == 0 && bracket == 0 && brace == 0 {
            return true;
        }
        match character {
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            '{' => brace += 1,
            '}' => brace = brace.saturating_sub(1),
            _ => {}
        }
    }
    false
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
