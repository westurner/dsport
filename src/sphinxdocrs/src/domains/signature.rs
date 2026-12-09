//! Shared declaration-signature helpers used by the native C and C++ domains.

const NON_NAMES: &[&str] = &[
    "auto", "bool", "char", "char8_t", "char16_t", "char32_t", "class", "const", "double", "enum",
    "float", "int", "long", "register", "restrict", "short", "signed", "struct", "typename",
    "union", "unsigned", "void", "volatile", "wchar_t", "_Atomic", "_Bool",
];
const NON_DECLARATOR_PREFIXES: &[&str] = &[
    "class", "const", "enum", "restrict", "struct", "typename", "union", "volatile", "_Atomic",
];

pub(crate) fn function_parameter_range(source: &str) -> Option<(usize, usize)> {
    let mut angle_depth = 0usize;
    let mut quote = None;
    let mut escaped = false;

    for (open, character) in source.char_indices() {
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
            '<' if !operator_angle(source, open) => angle_depth += 1,
            '>' => angle_depth = angle_depth.saturating_sub(1),
            '(' if angle_depth == 0 => {
                let close = matching_delimiter(source, open, '(', ')')?;
                let prefix = source[..open].trim_end();
                let inside = source[open + 1..close].trim();
                let after = source[close + 1..].trim_start();

                if prefix.ends_with("operator")
                    && inside.is_empty()
                    && (after.is_empty() || after.starts_with('('))
                {
                    continue;
                }

                let grouping_word = prefix
                    .split_whitespace()
                    .last()
                    .unwrap_or_default()
                    .trim_end_matches(['*', '&']);
                if matches!(
                    grouping_word,
                    "alignof" | "decltype" | "noexcept" | "sizeof" | "typeof"
                ) {
                    continue;
                }

                let first_inside = inside.trim_start();
                if (first_inside.starts_with('*') || first_inside.starts_with('&'))
                    && inside.contains('(')
                {
                    continue;
                }

                return Some((open, close));
            }
            _ => {}
        }
    }

    None
}

fn operator_angle(source: &str, position: usize) -> bool {
    let prefix = &source[..position];
    let Some(operator) = prefix.rfind("operator") else {
        return false;
    };
    prefix[operator + "operator".len()..]
        .chars()
        .all(|character| character == '<')
}

pub(crate) fn matching_delimiter(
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

pub(crate) fn c_declaration_delimiters_balanced(source: &str) -> bool {
    let mut expected = Vec::new();
    let mut quote = None;
    let mut escaped = false;
    for character in source.chars() {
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
            '(' => expected.push(')'),
            '[' => expected.push(']'),
            '{' => expected.push('}'),
            ')' | ']' | '}' if expected.pop() != Some(character) => return false,
            _ => {}
        }
    }
    quote.is_none() && expected.is_empty()
}

pub(crate) fn strip_c_user_attribute_prefix(
    source: &str,
    id_attributes: &[String],
    paren_attributes: &[String],
) -> Result<String, &'static str> {
    if !c_declaration_delimiters_balanced(source) {
        return Err("unbalanced delimiters");
    }

    let mut cursor = 0;
    loop {
        while let Some(character) = source[cursor..].chars().next()
            && character.is_whitespace()
        {
            cursor += character.len_utf8();
        }
        let start = cursor;
        let Some(first) = source[cursor..].chars().next() else {
            break;
        };
        if !first.is_ascii_alphabetic() && first != '_' {
            break;
        }
        cursor += first.len_utf8();
        while let Some(character) = source[cursor..].chars().next()
            && (character.is_ascii_alphanumeric() || character == '_')
        {
            cursor += character.len_utf8();
        }
        let attribute = &source[start..cursor];
        if id_attributes.iter().any(|name| name == attribute) {
            continue;
        }
        if !paren_attributes.iter().any(|name| name == attribute) {
            cursor = start;
            break;
        }

        while let Some(character) = source[cursor..].chars().next()
            && character.is_whitespace()
        {
            cursor += character.len_utf8();
        }
        if !source[cursor..].starts_with('(') {
            return Err("expected '(' after configured parenthesized attribute");
        }
        cursor = matching_delimiter(source, cursor, '(', ')')
            .map(|close| close + 1)
            .ok_or("unbalanced delimiters")?;
    }
    Ok(source[cursor..].trim_start().to_string())
}

pub(crate) fn split_parameters(parameters: &str) -> Vec<&str> {
    if parameters.trim().is_empty() {
        return Vec::new();
    }

    let mut result = Vec::new();
    let (mut angle, mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize, 0usize);
    let mut quote = None;
    let mut escaped = false;
    let mut start = 0usize;

    for (index, character) in parameters.char_indices() {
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
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            '{' => brace += 1,
            '}' => brace = brace.saturating_sub(1),
            ',' if angle == 0 && paren == 0 && bracket == 0 && brace == 0 => {
                result.push(parameters[start..index].trim());
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }
    result.push(parameters[start..].trim());
    result
}

pub(crate) fn last_top_level_word(source: &str) -> Option<&str> {
    let source = top_level_declaration_prefix(strip_trailing_semicolon(source)).trim_end();
    let mut last = None;
    let mut token_start = None;
    let (mut angle, mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize, 0usize);
    let mut quote = None;
    let mut escaped = false;

    for (index, character) in source.char_indices() {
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

        if character.is_whitespace() && angle == 0 && paren == 0 && bracket == 0 && brace == 0 {
            if let Some(start) = token_start.take() {
                last = Some(&source[start..index]);
            }
            continue;
        }
        token_start.get_or_insert(index);

        match character {
            '"' | '\'' => quote = Some(character),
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

    if let Some(start) = token_start {
        last = Some(&source[start..]);
    }
    last
}

pub(crate) fn template_parameter_name(parameter: &str) -> Option<&str> {
    let parameter = strip_default_value(parameter).trim();
    if let Some(name) = indirect_declarator_name(parameter) {
        return Some(name);
    }
    trailing_identifier(parameter)
}

pub(crate) fn declaration_source_line(
    source: &str,
    signature: &str,
    occurrence: usize,
) -> Option<u32> {
    let (directive, declaration) = signature.split_once(' ')?;
    let declaration = declaration.split_whitespace().collect::<Vec<_>>().join(" ");
    let directive = format!(".. {directive}::");
    source
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let line = line.trim_start();
            let body = line.strip_prefix(&directive)?.trim();
            (body.split_whitespace().collect::<Vec<_>>().join(" ") == declaration)
                .then_some(index as u32 + 1)
        })
        .nth(occurrence)
}

fn top_level_declaration_prefix(source: &str) -> &str {
    let (mut angle, mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize, 0usize);
    let mut quote = None;
    let mut escaped = false;

    for (index, character) in source.char_indices() {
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

        if angle == 0 && paren == 0 && bracket == 0 && brace == 0 {
            if character == '=' && is_assignment_equal(source, index) {
                return &source[..index];
            }
            if character == '{' {
                return &source[..index];
            }
            if character == ':'
                && !source[..index].ends_with(':')
                && !source[index + character.len_utf8()..].starts_with(':')
            {
                return &source[..index];
            }
        }

        match character {
            '"' | '\'' => quote = Some(character),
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
    source
}

pub(crate) fn strip_initializer(parameter: &str) -> &str {
    top_level_declaration_prefix(strip_default_value(parameter))
}

pub(crate) fn strip_cpp_attributes(source: &str) -> String {
    let mut result = String::with_capacity(source.len());
    let mut cursor = 0;
    let mut quote = None;
    let mut escaped = false;

    while cursor < source.len() {
        let character = source[cursor..].chars().next().unwrap_or_default();
        let character_len = character.len_utf8();

        if let Some(delimiter) = quote {
            result.push(character);
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
            cursor += character_len;
            continue;
        }

        if matches!(character, '"' | '\'') {
            quote = Some(character);
            result.push(character);
            cursor += character_len;
            continue;
        }

        if source[cursor..].starts_with("[[")
            && let Some(end) = matching_delimiter(source, cursor, '[', ']')
        {
            cursor = end + 1;
            continue;
        }

        if source[cursor..].starts_with("__attribute__")
            && source[..cursor]
                .chars()
                .next_back()
                .is_none_or(|previous| !previous.is_ascii_alphanumeric() && previous != '_')
        {
            let mut opening = cursor + "__attribute__".len();
            while let Some(character) = source[opening..]
                .chars()
                .next()
                .filter(|character| character.is_whitespace())
            {
                opening += character.len_utf8();
            }
            if source[opening..].starts_with('(')
                && let Some(end) = matching_delimiter(source, opening, '(', ')')
            {
                cursor = end + 1;
                continue;
            }
        }

        result.push(character);
        cursor += character_len;
    }
    result
}

fn is_assignment_equal(source: &str, index: usize) -> bool {
    let before = source[..index].chars().next_back();
    let after = source[index + 1..].chars().next();
    !matches!(before, Some('=' | '!' | '<' | '>')) && after != Some('=')
}

fn trailing_identifier(source: &str) -> Option<&str> {
    let end = source.trim_end().len();
    let bytes = source.as_bytes();
    let mut start = end;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    if start == end {
        return None;
    }
    let name = &source[start..end];
    (!NON_NAMES.contains(&name)).then_some(name)
}

pub(crate) fn parameter_name(parameter: &str) -> Option<&str> {
    let parameter =
        top_level_declaration_prefix(strip_default_value(strip_trailing_semicolon(parameter)))
            .trim();
    if parameter.is_empty() || parameter == "void" || parameter == "..." {
        return None;
    }

    if let Some(name) = indirect_declarator_name(parameter) {
        return Some(name);
    }

    let parameter = strip_array_suffixes(parameter);
    let end = parameter.trim_end().len();
    let bytes = parameter.as_bytes();
    let mut start = end;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    if start == end || (bytes[start].is_ascii_digit()) {
        return None;
    }

    let name = &parameter[start..end];
    if NON_NAMES.contains(&name) {
        return None;
    }
    let prefix = parameter[..start].trim_end();
    let preceding = parameter[..start].chars().next_back()?;
    if !preceding.is_whitespace() && !matches!(preceding, '*' | '&') {
        return None;
    }
    if prefix
        .split_whitespace()
        .all(|word| NON_DECLARATOR_PREFIXES.contains(&word.trim_matches(['*', '&'])))
    {
        return None;
    }
    Some(name)
}

fn indirect_declarator_name(parameter: &str) -> Option<&str> {
    for (open, character) in parameter.char_indices() {
        if character != '(' {
            continue;
        }
        let close = matching_delimiter(parameter, open, '(', ')')?;
        let declarator = parameter[open + 1..close].trim();
        let Some(pointer) = declarator.find(['*', '&']) else {
            continue;
        };
        let suffix = declarator[pointer + 1..].trim();
        let name = suffix
            .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
            .rfind(|part| !part.is_empty())?;
        if !NON_NAMES.contains(&name) && !name.as_bytes()[0].is_ascii_digit() {
            return Some(name);
        }
    }
    None
}

fn strip_array_suffixes(mut parameter: &str) -> &str {
    parameter = parameter.trim_end();
    while parameter.ends_with(']') {
        let mut depth = 0usize;
        let mut open = None;
        for (index, character) in parameter.char_indices().rev() {
            match character {
                ']' => depth += 1,
                '[' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        open = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(open) = open else {
            break;
        };
        parameter = parameter[..open].trim_end();
    }
    parameter
}

fn strip_default_value(parameter: &str) -> &str {
    let (mut angle, mut paren, mut bracket, mut brace) = (0usize, 0usize, 0usize, 0usize);
    let mut quote = None;
    let mut escaped = false;

    for (index, character) in parameter.char_indices() {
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
            '<' => angle += 1,
            '>' => angle = angle.saturating_sub(1),
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            '{' => brace += 1,
            '}' => brace = brace.saturating_sub(1),
            '=' if angle == 0
                && paren == 0
                && bracket == 0
                && brace == 0
                && is_assignment_equal(parameter, index) =>
            {
                return &parameter[..index];
            }
            _ => {}
        }
    }
    parameter
}

fn strip_trailing_semicolon(declaration: &str) -> &str {
    let declaration = declaration.trim_end();
    declaration
        .strip_suffix(';')
        .unwrap_or(declaration)
        .trim_end()
}

#[cfg(test)]
mod tests {
    use super::{
        declaration_source_line, function_parameter_range, parameter_name, split_parameters,
        template_parameter_name,
    };

    #[test]
    fn splits_nested_parameter_types_and_quoted_commas() {
        assert_eq!(
            split_parameters(r#"void (*callback)(int, "x,y"), std::pair<int, double> value"#),
            [
                r#"void (*callback)(int, "x,y")"#,
                "std::pair<int, double> value"
            ]
        );
    }

    #[test]
    fn extracts_indirect_and_ordinary_parameter_names() {
        assert_eq!(
            parameter_name("void (*callback)(int, double)"),
            Some("callback")
        );
        assert_eq!(parameter_name("int status"), Some("status"));
        assert_eq!(
            parameter_name("const std::pair<int, double>& value"),
            Some("value")
        );
        assert_eq!(parameter_name("int status = make(1, 2)"), Some("status"));
        assert_eq!(parameter_name("struct Device"), None);
        assert_eq!(parameter_name("void (*)(int, double)"), None);
        assert_eq!(parameter_name("unsigned long"), None);
    }

    #[test]
    fn extracts_bit_field_names_with_compact_and_initialized_widths() {
        for (declaration, name) in [
            ("int b:3", "b"),
            ("int b:8 = 42", "b"),
            ("int b:8{42}", "b"),
            ("int b:1 || new int{0}", "b"),
        ] {
            assert_eq!(parameter_name(declaration), Some(name), "{declaration}");
        }
    }

    #[test]
    fn finds_function_parameter_list_after_operator_name() {
        let declaration = "void operator()(std::pair<int, double> value)";
        let (open, close) = function_parameter_range(declaration).unwrap();
        assert_eq!(
            &declaration[open + 1..close],
            "std::pair<int, double> value"
        );

        let declaration = "void operator<(int left, int right)";
        let (open, close) = function_parameter_range(declaration).unwrap();
        assert_eq!(&declaration[open + 1..close], "int left, int right");
    }

    #[test]
    fn finds_original_source_line_for_object_directives() {
        let source = ".. c:struct:: CThing\n\n.. cpp:class:: CppThing\n";
        assert_eq!(
            declaration_source_line(source, "c:struct CThing", 0),
            Some(1)
        );
        assert_eq!(
            declaration_source_line(source, "cpp:class CppThing", 0),
            Some(3)
        );
    }

    #[test]
    fn cpp_template_parameter_names_follow_named_declarators() {
        let cases = [
            ("typename", None),
            ("typename T", Some("T")),
            ("typename...", None),
            ("typename... T", Some("T")),
            ("int", None),
            ("int N", Some("N")),
            ("int* N", Some("N")),
            ("int& N", Some("N")),
            ("int&... N", Some("N")),
            ("int*... N", Some("N")),
            ("int...", None),
            ("int... N", Some("N")),
            ("auto", None),
            ("auto...", None),
            ("int X::*", None),
            ("int X::*...", None),
            ("int (X::*)(bool)", None),
            ("int (X::*x)(bool)", Some("x")),
            ("int (X::*)(bool)...", None),
            ("template<typename> class", None),
            ("template<typename> class...", None),
        ];

        for (parameter, expected) in cases {
            assert_eq!(
                template_parameter_name(parameter),
                expected,
                "template parameter: {parameter}"
            );
        }
    }
}
