pub(crate) struct SignatureDisplay {
    pub text: String,
    pub removed_prefix: usize,
    pub insertion_point: usize,
    pub inserted_len: usize,
    pub replacements: Vec<SignatureReplacement>,
}

pub(crate) struct SignatureReplacement {
    pub start: usize,
    pub end: usize,
    pub replacement_len: usize,
}

pub(crate) fn domain_signature_text(sig_text: &str) -> SignatureDisplay {
    let mut display = domain_signature_base(sig_text);
    if sig_text.starts_with("cpp:") {
        replace_cpp_anonymous_names(sig_text, &mut display);
    }
    display
}

fn domain_signature_base(sig_text: &str) -> SignatureDisplay {
    let unchanged = || SignatureDisplay {
        text: sig_text.to_string(),
        removed_prefix: 0,
        insertion_point: 0,
        inserted_len: 0,
        replacements: Vec::new(),
    };
    let Some(space) = sig_text.find(' ') else {
        return unchanged();
    };
    let directive = &sig_text[..space];
    let prefix_len = space + 1;
    let rest = &sig_text[prefix_len..];

    if let Some(c_directive) = directive.strip_prefix("c:") {
        return c_signature_text(prefix_len, c_directive, rest);
    }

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
        return SignatureDisplay {
            text,
            removed_prefix: prefix_len,
            insertion_point,
            inserted_len: insertion.len(),
            replacements: Vec::new(),
        };
    }

    if directive == "cpp:concept" {
        if let Some(close) = template_parameters_end(rest) {
            let insertion_point = prefix_len + close + 1;
            let mut text = String::with_capacity(rest.len() + " concept".len());
            text.push_str(&rest[..=close]);
            text.push_str(" concept");
            text.push_str(&rest[close + 1..]);
            return SignatureDisplay {
                text,
                removed_prefix: prefix_len,
                insertion_point,
                inserted_len: " concept".len(),
                replacements: Vec::new(),
            };
        }
        let replacement = "concept ";
        return SignatureDisplay {
            text: format!("{replacement}{rest}"),
            removed_prefix: prefix_len,
            insertion_point: prefix_len,
            inserted_len: replacement.len(),
            replacements: Vec::new(),
        };
    }

    if directive == "cpp:type" {
        return cpp_type_signature(prefix_len, rest);
    }

    let replacement = match directive {
        "cpp:class" => "class ",
        "cpp:enum" => "enum ",
        "cpp:enum-class" => "enum class ",
        "cpp:enum-struct" => "enum struct ",
        "cpp:function" | "cpp:member" | "cpp:var" | "cpp:type" | "cpp:enumerator" => "",
        "cpp:namespace" => "namespace ",
        "cpp:struct" => "struct ",
        "cpp:union" => "union ",
        _ => return unchanged(),
    };
    SignatureDisplay {
        text: format!("{replacement}{rest}"),
        removed_prefix: prefix_len,
        insertion_point: prefix_len,
        inserted_len: replacement.len(),
        replacements: Vec::new(),
    }
}

fn replace_cpp_anonymous_names(sig_text: &str, display: &mut SignatureDisplay) {
    let mut replacements = Vec::new();
    let bytes = sig_text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'@' {
            index += 1;
            continue;
        }
        let start = index;
        index += 1;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
        {
            index += 1;
        }
        if index == start + 1 {
            continue;
        }

        let Some(display_start) = start.checked_sub(display.removed_prefix) else {
            continue;
        };
        let display_start = display_start
            + usize::from(start >= display.insertion_point) * display.inserted_len;
        let Some(display_end) = index.checked_sub(display.removed_prefix) else {
            continue;
        };
        let display_end = display_end
            + usize::from(index > display.insertion_point) * display.inserted_len;
        if display.text.get(display_start..display_end) != sig_text.get(start..index) {
            continue;
        }
        replacements.push(SignatureReplacement {
            start: display_start,
            end: display_end,
            replacement_len: "[anonymous]".len(),
        });
    }

    for replacement in replacements.iter().rev() {
        display.text.replace_range(
            replacement.start..replacement.end,
            "[anonymous]",
        );
    }
    display.replacements = replacements;
}

fn cpp_type_signature(prefix_len: usize, rest: &str) -> SignatureDisplay {
    let template_end = template_parameters_end(rest);
    let declaration = template_end
        .map_or(rest, |end| &rest[end + 1..])
        .trim_start();
    if ["typedef ", "using ", "type "]
        .iter()
        .any(|keyword| declaration.starts_with(keyword))
    {
        return SignatureDisplay {
            text: rest.to_string(),
            removed_prefix: prefix_len,
            insertion_point: prefix_len,
            inserted_len: 0,
            replacements: Vec::new(),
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
        SignatureDisplay {
            text,
            removed_prefix: prefix_len,
            insertion_point: prefix_len + template_end + 1,
            inserted_len: insertion.len(),
            replacements: Vec::new(),
        }
    } else {
        let insertion = format!("{keyword} ");
        SignatureDisplay {
            text: format!("{insertion}{rest}"),
            removed_prefix: prefix_len,
            insertion_point: prefix_len,
            inserted_len: insertion.len(),
            replacements: Vec::new(),
        }
    }
}

fn c_signature_text(prefix_len: usize, directive: &str, rest: &str) -> SignatureDisplay {
    let keyword = match directive {
        "struct" => "struct ",
        "union" => "union ",
        "enum" => "enum ",
        "function" | "member" | "type" | "var" | "macro" | "enumerator" => "",
        _ => {
            return SignatureDisplay {
                text: format!("c:{directive} {rest}"),
                removed_prefix: 0,
                insertion_point: 0,
                inserted_len: 0,
                replacements: Vec::new(),
            };
        }
    };
    if matches!(directive, "struct" | "union" | "enum") && rest.starts_with('@') {
        let anonymous_end = rest.find('.').unwrap_or(rest.len());
        let suffix = &rest[anonymous_end..];
        let inserted = format!("{keyword}[anonymous]");
        return SignatureDisplay {
            text: format!("{inserted}{suffix}"),
            removed_prefix: prefix_len + anonymous_end,
            insertion_point: prefix_len,
            inserted_len: inserted.len(),
            replacements: Vec::new(),
        };
    }
    SignatureDisplay {
        text: format!("{keyword}{rest}"),
        removed_prefix: prefix_len,
        insertion_point: prefix_len,
        inserted_len: keyword.len(),
        replacements: Vec::new(),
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
