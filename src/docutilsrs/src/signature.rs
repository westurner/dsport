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
        "cpp:enumerator" | "cpp:function" | "cpp:member" | "cpp:type" | "cpp:var" => "",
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
        while index < bytes.len() && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
        {
            index += 1;
        }
        if index == start + 1 {
            continue;
        }

        let display_start = start - display.removed_prefix;
        let display_start =
            display_start + usize::from(start >= display.insertion_point) * display.inserted_len;
        let display_end = index - display.removed_prefix;
        let display_end =
            display_end + usize::from(index > display.insertion_point) * display.inserted_len;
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
        display
            .text
            .replace_range(replacement.start..replacement.end, "[anonymous]");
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
        "enum" => "enum ",
        "enumerator" | "function" | "macro" | "member" | "type" | "var" => "",
        "struct" => "struct ",
        "union" => "union ",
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
    let normalized_rest = normalize_c_attribute_display(directive, rest);
    let rest = normalized_rest.as_str();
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

fn normalize_c_attribute_display(directive: &str, source: &str) -> String {
    let mut normalized = replace_outside_quoted(source, "[ [ ] ]", "[[ ]]");
    if directive == "function" {
        normalized = move_gnu_attribute_before_specifiers(&normalized);
    }
    if directive == "member" {
        normalized = normalize_c_pointer_attribute_qualifiers(&normalized);
    }
    normalized
}

fn find_outside_quoted(source: &str, needle: &str) -> Option<usize> {
    let mut cursor = 0;
    let mut quote = None;
    let mut escaped = false;
    while cursor < source.len() {
        let character = source[cursor..].chars().next()?;
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
        } else if matches!(character, '"' | '\'') {
            quote = Some(character);
        } else if source[cursor..].starts_with(needle) {
            return Some(cursor);
        }
        cursor += character.len_utf8();
    }
    None
}

fn replace_outside_quoted(source: &str, needle: &str, replacement: &str) -> String {
    let mut normalized = String::with_capacity(source.len());
    let mut cursor = 0;
    let mut quote = None;
    let mut escaped = false;
    while cursor < source.len() {
        if quote.is_none() && source[cursor..].starts_with(needle) {
            normalized.push_str(replacement);
            cursor += needle.len();
            continue;
        }
        let character = source[cursor..].chars().next().unwrap_or_default();
        normalized.push(character);
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
        } else if matches!(character, '"' | '\'') {
            quote = Some(character);
        }
        cursor += character.len_utf8();
    }
    normalized
}

fn move_gnu_attribute_before_specifiers(source: &str) -> String {
    let Some(start) = find_outside_quoted(source, "__attribute__") else {
        return source.to_string();
    };
    let prefix = source[..start].trim();
    if prefix.is_empty()
        || !prefix.split_whitespace().all(|specifier| {
            matches!(
                specifier,
                "auto"
                    | "extern"
                    | "inline"
                    | "register"
                    | "static"
                    | "thread_local"
                    | "_Thread_local"
                    | "__inline"
                    | "__inline__"
            )
        })
    {
        return source.to_string();
    }
    let Some(open) = source[start..].find('(').map(|offset| start + offset) else {
        return source.to_string();
    };
    let Some(close) = matching_signature_delimiter(source, open, '(', ')') else {
        return source.to_string();
    };
    let end = close + 1;
    let suffix = source[end..].trim_start();
    if suffix.is_empty() {
        return source.to_string();
    }
    format!("{} {prefix} {suffix}", &source[start..end])
}

fn normalize_c_pointer_attribute_qualifiers(source: &str) -> String {
    let Some(star) = find_outside_quoted(source, "*const ") else {
        return source.to_string();
    };
    let attributes_start = star + "*const ".len();
    let mut cursor = attributes_start;
    let mut attribute_count = 0;
    loop {
        let whitespace_start = cursor;
        while source[cursor..].starts_with(char::is_whitespace) {
            cursor += source[cursor..]
                .chars()
                .next()
                .expect("whitespace was checked")
                .len_utf8();
        }
        if !source[cursor..].starts_with("[[") {
            cursor = whitespace_start;
            break;
        }
        let Some(end) = matching_signature_delimiter(source, cursor, '[', ']') else {
            return source.to_string();
        };
        cursor = end + 1;
        attribute_count += 1;
    }
    if attribute_count == 0 {
        return source.to_string();
    }
    let attributes_end = cursor;

    let mut qualifiers = Vec::new();
    loop {
        let mut word_start = cursor;
        while source[word_start..].starts_with(char::is_whitespace) {
            word_start += source[word_start..]
                .chars()
                .next()
                .expect("whitespace was checked")
                .len_utf8();
        }
        let word_end = source[word_start..]
            .find(|character: char| !character.is_ascii_alphanumeric() && character != '_')
            .map_or(source.len(), |offset| word_start + offset);
        let word = &source[word_start..word_end];
        if !matches!(word, "const" | "volatile" | "restrict") {
            break;
        }
        qualifiers.push(word);
        cursor = word_end;
    }

    let mut result = String::with_capacity(source.len());
    result.push_str(&source[..star + 1]);
    result.push_str(source[attributes_start..attributes_end].trim());
    result.push(' ');
    if !qualifiers.is_empty() {
        result.push_str(&qualifiers.join(" "));
        if !qualifiers.contains(&"const") {
            result.push(' ');
            result.push_str("const");
        }
    } else {
        result.push_str("const");
    }
    result.push_str(&source[cursor..]);
    result
}

fn matching_signature_delimiter(
    source: &str,
    open: usize,
    opening: char,
    closing: char,
) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;

    for (offset, character) in source[open..].char_indices() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            character if character == opening => depth += 1,
            character if character == closing => {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_supported_domain_prefixes_and_preserves_unknown_signatures() {
        for (signature, expected) in [
            ("cpp:class Widget", "class Widget"),
            ("cpp:enum-class Color", "enum class Color"),
            ("cpp:enum-struct Color", "enum struct Color"),
            ("cpp:namespace ns", "namespace ns"),
            ("cpp:union Value", "union Value"),
            ("c:enum Color", "enum Color"),
            ("c:struct Node", "struct Node"),
            ("c:union Value", "union Value"),
            ("c:function f()", "f()"),
            ("cpp:unknown Thing", "cpp:unknown Thing"),
            ("c:unknown Thing", "c:unknown Thing"),
            ("cpp:class", "cpp:class"),
        ] {
            assert_eq!(
                domain_signature_text(signature).text,
                expected,
                "{signature}"
            );
        }
    }

    #[test]
    fn inserts_cpp_template_and_concept_keywords() {
        for (signature, expected) in [
            ("cpp:class template<T> Thing", "template<T> class Thing"),
            ("cpp:class template<T>Thing", "template<T> class Thing"),
            ("cpp:class template<T>", "template<T> class"),
            ("cpp:struct template<T> Thing", "template<T> struct Thing"),
            ("cpp:concept template<T> C", "template<T> concept C"),
            ("cpp:concept C", "concept C"),
        ] {
            assert_eq!(
                domain_signature_text(signature).text,
                expected,
                "{signature}"
            );
        }
    }

    #[test]
    fn infers_cpp_type_declaration_keywords() {
        for (signature, expected) in [
            ("cpp:type Alias", "type Alias"),
            ("cpp:type unsigned long", "typedef unsigned long"),
            ("cpp:type Alias = int", "using Alias = int"),
            ("cpp:type using Alias = int", "using Alias = int"),
            (
                "cpp:type template<T> Alias = int",
                "template<T> using Alias = int",
            ),
            ("cpp:type template<T>Alias", "template<T> type Alias"),
            ("cpp:type template<T>", "template<T> type"),
            (
                "cpp:type template<T> typedef Alias",
                "template<T> typedef Alias",
            ),
        ] {
            assert_eq!(
                domain_signature_text(signature).text,
                expected,
                "{signature}"
            );
        }
    }

    #[test]
    fn replaces_cpp_and_c_anonymous_names() {
        for (signature, expected) in [
            ("cpp:class @123::Widget", "class [anonymous]::Widget"),
            ("cpp:function f(@123)", "f([anonymous])"),
            ("cpp:class @some_name", "class [anonymous]"),
            ("cpp:class @::Widget", "class @::Widget"),
            ("c:struct @123.field", "struct [anonymous].field"),
            ("c:enum @456", "enum [anonymous]"),
        ] {
            assert_eq!(
                domain_signature_text(signature).text,
                expected,
                "{signature}"
            );
        }

        let mut mismatched_display = SignatureDisplay {
            text: "cpp:class @other".to_string(),
            removed_prefix: 0,
            insertion_point: 0,
            inserted_len: 0,
            replacements: Vec::new(),
        };
        replace_cpp_anonymous_names("cpp:class @name", &mut mismatched_display);
        assert!(mismatched_display.replacements.is_empty());
    }

    #[test]
    fn normalizes_c_attributes_and_function_specifiers() {
        assert_eq!(
            domain_signature_text(r#"c:member int *const [[nodiscard]] volatile ptr"#).text,
            "int *[[nodiscard]] volatile const ptr"
        );
        assert_eq!(
            domain_signature_text("c:member int *const const ptr").text,
            "int *const const ptr"
        );
        assert_eq!(
            domain_signature_text("c:member int *const [[nodiscard] ptr").text,
            "int *const [[nodiscard] ptr"
        );
        assert_eq!(
            domain_signature_text("c:function static __attribute__((noreturn)) void f()").text,
            "__attribute__((noreturn)) static void f()"
        );
        assert_eq!(
            domain_signature_text("c:function static __attribute__((noreturn))").text,
            "static __attribute__((noreturn))"
        );
    }

    #[test]
    fn respects_quotes_when_finding_and_replacing_attributes() {
        assert_eq!(
            find_outside_quoted(r#"const char *s = "__attribute__";"#, "__attribute__"),
            None
        );
        assert_eq!(
            find_outside_quoted(
                r#"const char *s = "escaped \" quote"; __attribute__"#,
                "__attribute__"
            ),
            Some(36)
        );
        assert_eq!(
            replace_outside_quoted(r#"[ [ ] ] and "[ [ ] ]""#, "[ [ ] ]", "[[ ]]"),
            r#"[[ ]] and "[ [ ] ]""#
        );
        assert_eq!(
            replace_outside_quoted(r#""a\"b [ [ ] ]" [ [ ] ]"#, "[ [ ] ]", "[[ ]]"),
            r#""a\"b [ [ ] ]" [[ ]]"#
        );
    }

    #[test]
    fn moves_gnu_attributes_only_for_supported_declarations() {
        for source in [
            "int f()",
            "__attribute__((noreturn)) void f()",
            "typedef __attribute__((noreturn)) int f()",
            "static __attribute__",
            "static __attribute__((noreturn) void f()",
            "static __attribute__((noreturn))",
        ] {
            assert_eq!(move_gnu_attribute_before_specifiers(source), source);
        }
        assert_eq!(
            move_gnu_attribute_before_specifiers("static __attribute__((noreturn)) void f()"),
            "__attribute__((noreturn)) static void f()"
        );
    }

    #[test]
    fn normalizes_pointer_attributes_with_and_without_qualifiers() {
        assert_eq!(
            normalize_c_pointer_attribute_qualifiers("int *const [[a]] [[b]] ptr"),
            "int *[[a]] [[b]] const ptr"
        );
        assert_eq!(
            normalize_c_pointer_attribute_qualifiers("int *const [[a]] volatile ptr"),
            "int *[[a]] volatile const ptr"
        );
        assert_eq!(
            normalize_c_pointer_attribute_qualifiers("int *const [[a]] const ptr"),
            "int *[[a]] const ptr"
        );
        assert_eq!(
            normalize_c_pointer_attribute_qualifiers("int *const ptr"),
            "int *const ptr"
        );
        assert_eq!(
            normalize_c_pointer_attribute_qualifiers("int *const [[a] ptr"),
            "int *const [[a] ptr"
        );
        assert_eq!(
            normalize_c_pointer_attribute_qualifiers("int ptr"),
            "int ptr"
        );
    }

    #[test]
    fn matches_nested_signature_delimiters_and_quoted_text() {
        assert_eq!(matching_signature_delimiter("()", 0, '(', ')'), Some(1));
        let escaped_quote = r#"("a\"(b)")"#;
        assert_eq!(
            matching_signature_delimiter(escaped_quote, 0, '(', ')'),
            Some(escaped_quote.len() - 1)
        );
        assert_eq!(matching_signature_delimiter(")", 0, '(', ')'), None);
        assert_eq!(matching_signature_delimiter("(unclosed", 0, '(', ')'), None);
        assert_eq!(
            matching_signature_delimiter(r#"("unclosed)"#, 0, '(', ')'),
            None
        );
    }

    #[test]
    fn recognizes_only_top_level_type_separators() {
        assert_eq!(contains_top_level_equal("Alias = int"), true);
        assert_eq!(contains_top_level_equal("Pair<A = B>"), false);
        assert_eq!(contains_top_level_equal("f(a = b)"), false);
        assert_eq!(contains_top_level_equal("x[0 = 1]"), false);
        assert_eq!(contains_top_level_equal("x{a = b}"), false);
        assert_eq!(contains_top_level_equal(">>="), true);

        assert_eq!(has_top_level_whitespace("unsigned long"), true);
        assert_eq!(has_top_level_whitespace("Pair<A B>"), false);
        assert_eq!(has_top_level_whitespace("f(a b)"), false);
        assert_eq!(has_top_level_whitespace("x[a b]"), false);
        assert_eq!(has_top_level_whitespace("x{a b}"), false);
    }

    #[test]
    fn finds_balanced_template_parameter_lists() {
        assert_eq!(template_parameters_end("name"), None);
        assert_eq!(template_parameters_end("other<T>"), None);
        assert_eq!(template_parameters_end("template<>"), Some(9));
        assert_eq!(template_parameters_end("template<T, Pair<U>>"), Some(19));
        assert_eq!(template_parameters_end("template<<T>"), None);
    }
}
