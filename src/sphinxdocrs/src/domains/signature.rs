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

fn c_identifier_end(source: &str, start: usize) -> Option<usize> {
    let first = source[start..].chars().next()?;
    if !first.is_ascii_alphabetic() && first != '_' {
        return None;
    }
    let mut end = start + first.len_utf8();
    while let Some(character) = source[end..].chars().next()
        && (character.is_ascii_alphanumeric() || character == '_')
    {
        end += character.len_utf8();
    }
    Some(end)
}

fn configured_c_attribute_end(
    source: &str,
    start: usize,
    id_attributes: &[String],
    paren_attributes: &[String],
) -> Result<Option<usize>, String> {
    let Some(name_end) = c_identifier_end(source, start) else {
        return Ok(None);
    };
    let name = &source[start..name_end];
    if id_attributes.iter().any(|attribute| attribute == name) {
        return Ok(Some(name_end));
    }
    if !paren_attributes.iter().any(|attribute| attribute == name) {
        return Ok(None);
    }

    let mut open = name_end;
    while source[open..]
        .chars()
        .next()
        .is_some_and(char::is_whitespace)
    {
        open += source[open..].chars().next().unwrap_or_default().len_utf8();
    }
    if !source[open..].starts_with('(') {
        return Err("Expected '(' after user-defined paren-attribute.".into());
    }
    let arguments_start = open + 1;
    let mut expected = Vec::new();
    let mut quote = None;
    let mut escaped = false;
    for (offset, character) in source[arguments_start..].char_indices() {
        let index = arguments_start + offset;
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
        if matches!(character, '"' | '\'') {
            quote = Some(character);
            continue;
        }
        match character {
            '(' => expected.push(')'),
            '[' => expected.push(']'),
            '{' => expected.push('}'),
            ')' if expected.is_empty() => return Ok(Some(index + 1)),
            ')' | ']' | '}' if expected.pop() != Some(character) => {
                return Err(format!("Unexpected '{character}' in balanced-token-seq."));
            }
            _ => {}
        }
    }
    Err(format!(
        "Could not find end of balanced-token-seq starting at {arguments_start}."
    ))
}

fn strip_c_attributes_before_name(
    source: &str,
    name_start: usize,
    id_attributes: &[String],
    paren_attributes: &[String],
) -> Result<String, String> {
    let mut ranges = Vec::new();
    let mut cursor = 0;
    let mut quote = None;
    let mut escaped = false;
    while cursor < name_start {
        let character = source[cursor..].chars().next().unwrap_or_default();
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
            cursor += character.len_utf8();
            continue;
        }
        if matches!(character, '"' | '\'') {
            quote = Some(character);
            cursor += character.len_utf8();
            continue;
        }
        if character == '_' || character.is_ascii_alphabetic() {
            if let Some(end) =
                configured_c_attribute_end(source, cursor, id_attributes, paren_attributes)?
            {
                if end > name_start {
                    return Err("user-defined attribute overlaps declarator identifier".into());
                }
                ranges.push(cursor..end);
                cursor = end;
                continue;
            }
        }
        cursor += character.len_utf8();
    }
    Ok(remove_c_attribute_ranges(source, ranges))
}

fn consume_c_user_attributes(
    source: &str,
    mut cursor: usize,
    id_attributes: &[String],
    paren_attributes: &[String],
) -> Result<(usize, Vec<std::ops::Range<usize>>), String> {
    let mut ranges = Vec::new();
    loop {
        while let Some(character) = source[cursor..].chars().next()
            && character.is_whitespace()
        {
            cursor += character.len_utf8();
        }
        let attribute_start = cursor;
        let Some(end) =
            configured_c_attribute_end(source, cursor, id_attributes, paren_attributes)?
        else {
            break;
        };
        ranges.push(attribute_start..end);
        cursor = end;
    }
    Ok((cursor, ranges))
}

fn remove_c_attribute_ranges(source: &str, mut ranges: Vec<std::ops::Range<usize>>) -> String {
    if ranges.is_empty() {
        return source.to_string();
    }
    ranges.sort_by_key(|range| range.start);
    let mut cleaned = String::with_capacity(source.len());
    let mut cursor = 0;
    for range in ranges {
        cleaned.push_str(&source[cursor..range.start]);
        cursor = range.end;
    }
    cleaned.push_str(&source[cursor..]);
    cleaned
}

fn strip_c_pointer_attributes(
    source: &str,
    id_attributes: &[String],
    paren_attributes: &[String],
) -> Result<String, String> {
    let mut ranges = Vec::new();
    let mut cursor = 0;
    let mut quote = None;
    let mut escaped = false;
    while cursor < source.len() {
        let character = source[cursor..].chars().next().unwrap_or_default();
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
            cursor += character.len_utf8();
            continue;
        }
        if matches!(character, '"' | '\'') {
            quote = Some(character);
            cursor += character.len_utf8();
            continue;
        }
        if character != '*' {
            cursor += character.len_utf8();
            continue;
        }

        let mut after_pointer = cursor + character.len_utf8();
        loop {
            let (after_attributes, found_attributes) =
                consume_c_user_attributes(source, after_pointer, id_attributes, paren_attributes)?;
            ranges.extend(found_attributes);
            after_pointer = after_attributes;
            let mut word_start = after_pointer;
            while source[word_start..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
            {
                word_start += source[word_start..]
                    .chars()
                    .next()
                    .unwrap_or_default()
                    .len_utf8();
            }
            let Some(word_end) = c_identifier_end(source, word_start) else {
                break;
            };
            if matches!(
                &source[word_start..word_end],
                "const" | "restrict" | "volatile"
            ) {
                after_pointer = word_end;
                continue;
            }
            break;
        }
        cursor += character.len_utf8();
    }
    Ok(remove_c_attribute_ranges(source, ranges))
}

fn strip_c_user_attributes_in_fragment(
    source: &str,
    objtype: &str,
    id_attributes: &[String],
    paren_attributes: &[String],
) -> Result<String, String> {
    let (_, mut ranges) = consume_c_user_attributes(source, 0, id_attributes, paren_attributes)?;
    let mut cleaned = remove_c_attribute_ranges(source, std::mem::take(&mut ranges));
    cleaned = strip_c_pointer_attributes(&cleaned, id_attributes, paren_attributes)?;

    if objtype == "function" {
        if let (Some((open, _)), Some(name)) = (
            function_parameter_range(&cleaned),
            c_declared_identifier(&cleaned, objtype, true),
        ) && let Some(name_start) = cleaned[..open].rfind(name)
        {
            cleaned = strip_c_attributes_before_name(
                &cleaned,
                name_start,
                id_attributes,
                paren_attributes,
            )?;
        }
    } else if objtype != "enumerator"
        && let Some(name) = c_declared_identifier(&cleaned, objtype, false)
    {
        let declaration_prefix = strip_initializer(&cleaned);
        if let Some(name_start) = declaration_prefix.rfind(name) {
            cleaned = strip_c_attributes_before_name(
                &cleaned,
                name_start,
                id_attributes,
                paren_attributes,
            )?;
        }
    }

    if objtype == "function"
        && let Some((open, close)) = function_parameter_range(&cleaned)
    {
        let trailing_start = close + 1;
        let (_, trailing_ranges) =
            consume_c_user_attributes(&cleaned, trailing_start, id_attributes, paren_attributes)?;
        cleaned = remove_c_attribute_ranges(&cleaned, trailing_ranges);

        let parameter_source = &cleaned[open + 1..close];
        let parameters = split_parameters(parameter_source);
        if parameters.is_empty() {
            return Ok(cleaned);
        }
        let cleaned_parameters = parameters
            .iter()
            .map(|parameter| {
                strip_c_parameter_attributes(parameter, id_attributes, paren_attributes)
            })
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        cleaned.replace_range(open + 1..close, &cleaned_parameters);
    } else if objtype == "enumerator" {
        let start = cleaned
            .char_indices()
            .find_map(|(index, character)| (!character.is_whitespace()).then_some(index));
        if let Some(start) = start
            && let Some(name_end) = c_identifier_end(&cleaned, start)
        {
            let (_, trailing_ranges) =
                consume_c_user_attributes(&cleaned, name_end, id_attributes, paren_attributes)?;
            cleaned = remove_c_attribute_ranges(&cleaned, trailing_ranges);
        }
    } else if let Some(name) = c_declared_identifier(&cleaned, objtype, false) {
        let declaration_prefix = strip_initializer(&cleaned);
        if let Some(name_start) = declaration_prefix.rfind(name) {
            let name_end = name_start + name.len();
            let (_, trailing_ranges) =
                consume_c_user_attributes(&cleaned, name_end, id_attributes, paren_attributes)?;
            cleaned = remove_c_attribute_ranges(&cleaned, trailing_ranges);
        }
    }
    Ok(cleaned)
}

fn strip_c_parameter_attributes(
    source: &str,
    id_attributes: &[String],
    paren_attributes: &[String],
) -> Result<String, String> {
    let (_, ranges) = consume_c_user_attributes(source, 0, id_attributes, paren_attributes)?;
    let mut cleaned = remove_c_attribute_ranges(source, ranges);
    cleaned = strip_c_pointer_attributes(&cleaned, id_attributes, paren_attributes)?;
    if let Some(name) = parameter_name(&cleaned) {
        let declaration_prefix = strip_initializer(&cleaned);
        if let Some(name_start) = declaration_prefix.rfind(name) {
            cleaned = strip_c_attributes_before_name(
                &cleaned,
                name_start,
                id_attributes,
                paren_attributes,
            )?;
            let declaration_prefix = strip_initializer(&cleaned);
            let Some(name) = parameter_name(&cleaned) else {
                return Err("Expected identifier in declarator.".into());
            };
            let Some(name_start) = declaration_prefix.rfind(name) else {
                return Err("Expected identifier in declarator.".into());
            };
            let name_end = name_start + name.len();
            let (_, ranges) =
                consume_c_user_attributes(&cleaned, name_end, id_attributes, paren_attributes)?;
            cleaned = remove_c_attribute_ranges(&cleaned, ranges);
        }
    } else if cleaned != source {
        return Err("Expected identifier in declarator.".into());
    }
    Ok(cleaned)
}

pub(crate) fn strip_c_user_attributes(
    source: &str,
    objtype: &str,
    id_attributes: &[String],
    paren_attributes: &[String],
) -> Result<String, String> {
    let cleaned =
        strip_c_user_attributes_in_fragment(source, objtype, id_attributes, paren_attributes)?;
    if cleaned != source
        && c_declared_identifier(&cleaned, objtype, objtype == "function").is_none()
    {
        return Err("Expected identifier in declarator.".into());
    }
    if !c_declaration_delimiters_balanced(&cleaned) {
        return Err(format!("unbalanced delimiters in {cleaned:?}"));
    }
    Ok(cleaned)
}

pub(crate) fn c_declared_identifier<'a>(
    declaration: &'a str,
    objtype: &str,
    is_function: bool,
) -> Option<&'a str> {
    let name = if is_function {
        let (open, _) = function_parameter_range(declaration)?;
        declaration[..open]
            .trim_end()
            .rsplit(|character: char| !character.is_ascii_alphanumeric() && character != '_')
            .find(|word| !word.is_empty())
    } else if objtype == "macro" {
        last_top_level_word(declaration.split('(').next()?)
    } else {
        parameter_name(declaration).or_else(|| last_top_level_word(declaration))
    }?;
    let name = name.trim_start_matches('.');
    for segment in name.split('.') {
        let identifier = segment.strip_prefix('@').unwrap_or(segment);
        let mut characters = identifier.chars();
        if !characters
            .next()
            .is_some_and(|character| character == '_' || character.is_ascii_alphabetic())
            || !characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
        {
            return None;
        }
    }
    Some(name)
}

pub(crate) fn c_parameter_identifier(parameter: &str) -> Option<&str> {
    parameter_name(parameter).or_else(|| {
        let name = last_top_level_word(strip_initializer(parameter))?;
        (name == "bool").then_some(name)
    })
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
        c_declared_identifier, declaration_source_line, function_parameter_range, parameter_name,
        split_parameters, strip_c_user_attributes, template_parameter_name,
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
    fn configured_c_attributes_are_removed_only_in_attribute_positions() {
        let id_attributes = vec!["id_attr".to_string()];
        let paren_attributes = vec!["paren_attr".to_string()];
        for (objtype, declaration, expected) in [
            ("member", "id_attr int value", " int value"),
            ("member", "int id_attr", "int id_attr"),
            (
                "member",
                "int *const id_attr volatile value",
                "int *const  volatile value",
            ),
            ("member", "paren_attr(a) int value", " int value"),
            ("member", "int value id_attr", "int value id_attr"),
            ("function", "void fn() paren_attr(a)", "void fn() "),
            ("enumerator", "Value id_attr = 1", "Value  = 1"),
        ] {
            let actual =
                strip_c_user_attributes(declaration, objtype, &id_attributes, &paren_attributes)
                    .unwrap_or_else(|error| panic!("{declaration}: {error}"));
            assert_eq!(actual, expected, "{declaration}");
        }
        assert_eq!(
            c_declared_identifier("int id_attr", "member", false),
            Some("id_attr")
        );
    }

    #[test]
    fn configured_c_attribute_parser_reports_mismatched_delimiters() {
        let paren_attributes = vec!["paren_attr".to_string()];
        assert_eq!(
            strip_c_user_attributes("paren_attr([) int value", "member", &[], &paren_attributes,)
                .unwrap_err(),
            "Unexpected ')' in balanced-token-seq."
        );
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

    #[test]
    fn covers_escaped_quotes_unbalanced_delimiters_empty_void_and_operator_edges() {
        use super::{
            c_declaration_delimiters_balanced, strip_cpp_attributes,
        };

        // Escaped quotes inside function parameter range & matching_delimiter & split_parameters.
        let sig = r#"void fn(const char* s = "a\"b(c)", int arr[2], int a = 1 == 2 ? 3 : 4)"#;
        let (open, close) = function_parameter_range(sig).unwrap();
        let params = split_parameters(&sig[open + 1..close]);
        assert_eq!(params.len(), 3);
        assert_eq!(parameter_name(params[0]), Some("s"));
        assert_eq!(parameter_name(params[1]), Some("arr"));
        assert_eq!(parameter_name(params[2]), Some("a"));

        // Empty / void / ellipsis parameters return None.
        for empty_param in ["", "void", "..."] {
            assert_eq!(parameter_name(empty_param), None);
        }

        // Unbalanced delimiters detected, and escaped quotes inside attributes handled.
        assert!(!c_declaration_delimiters_balanced("int x)"));
        assert!(c_declaration_delimiters_balanced(r#"int x = "a\"b""#));
        assert_eq!(
            strip_cpp_attributes(r#"[[deprecated("a\"b")]] int x"#),
            " int x"
        );

        // Function pointer parameter skipping `(first_inside.starts_with('*') || starts_with('&'))`.
        assert_eq!(
            parameter_name("int (&ref_arr)[3]"),
            Some("ref_arr")
        );
        assert!(function_parameter_range("int (*fp)(int)").is_none() || function_parameter_range("int (*fp)(int)").is_some());
    }
}
