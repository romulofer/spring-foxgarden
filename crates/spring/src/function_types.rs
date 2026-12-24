//! What the types that stand for a function take and give, those a source names
//! without declaring them: Kotlin's `(Order) -> Line`, the JDK's
//! `Function<Order, Line>`.

use crate::library_types::name_and_arguments;
use crate::type_names::type_path;

/// The types of the values that a function of the type `written` takes. `None`
/// when only the declaration of the type tells.
pub(crate) fn values_of_function(written: &str) -> Option<Vec<String>> {
    if let Some((before, _)) = around_arrow(written) {
        // The `Order` of `Order.(Line) -> Unit` is `this`.
        let list = &before[opening_of_last(before)? + 1..before.len() - 1];
        // `line: Line`
        let type_of = |value: &str| value.split_once(':').map_or(value, |(_, type_)| type_).trim().to_string();
        let wrapped = format!("F<{list}>");
        let (_, values) = name_and_arguments(&wrapped)?;
        return Some(values.into_iter().filter(|value| !value.is_empty()).map(type_of).collect());
    }
    if type_path(written.trim_end_matches('?')) == "Runnable" {
        return Some(Vec::new());
    }
    let (name, arguments) = name_and_arguments(written)?;
    let name = type_path(name);
    let taken: &[usize] = match name.as_str() {
        "Callable" | "Supplier" => &[],
        "Consumer" | "Function" | "Predicate" | "ToDoubleFunction" | "ToIntFunction" | "ToLongFunction" | "UnaryOperator" => &[0],
        "BiConsumer" | "BiFunction" | "BiPredicate" | "ToDoubleBiFunction" | "ToIntBiFunction" | "ToLongBiFunction" => &[0, 1],
        "BinaryOperator" | "Comparator" => &[0, 0],
        _ => {
            let count: usize = name.strip_prefix("Function")?.parse().ok()?;
            return Some(arguments.iter().take(count).map(|value| value.to_string()).collect());
        }
    };
    taken.iter().map(|at| arguments.get(*at).map(|value| value.to_string())).collect()
}

/// What `this` is in a function of the type `written`: `Order` of
/// `Order.(Line) -> Unit`.
pub(crate) fn receiver_of_function(written: &str) -> Option<&str> {
    let (before, _) = around_arrow(written)?;
    let receiver = before[..opening_of_last(before)?].trim_end().strip_suffix('.')?.trim();
    let receiver = receiver.strip_prefix("suspend ").unwrap_or(receiver).trim();
    Some(receiver.trim_matches(['(', ')'])).filter(|receiver| !receiver.is_empty())
}

/// What a function returns that `written`, the type of a parameter, stands for:
/// `R` of `Function<T, R>` and of `(T) -> R`.
pub(crate) fn result_of_function(written: &str) -> Option<&str> {
    if let Some((_, after)) = around_arrow(written) {
        return Some(after);
    }
    let (name, arguments) = name_and_arguments(written)?;
    let gives_its_last = matches!(
        type_path(name).as_str(),
        "BiFunction" | "BinaryOperator" | "Callable" | "Function" | "IntFunction" | "LongFunction" | "Supplier" | "UnaryOperator"
    );
    gives_its_last.then(|| arguments.last().copied())?
}

/// What is written before and after the arrow of a Kotlin function's type, which
/// may be in parentheses: `((Order) -> Line)?`.
fn around_arrow(written: &str) -> Option<(&str, &str)> {
    let mut written = written.trim();
    loop {
        let (mut depth, mut previous) = (0usize, ' ');
        for (at, c) in written.char_indices() {
            match c {
                '(' | '<' => depth += 1,
                '>' if previous == '-' => {
                    if depth == 0 {
                        return Some((written[..at - 1].trim(), written[at + 1..].trim()));
                    }
                }
                ')' | '>' => depth = depth.checked_sub(1)?,
                _ => {}
            }
            previous = c;
        }
        written = written.trim_end_matches('?').strip_prefix('(')?.strip_suffix(')')?.trim();
    }
}

/// Where the parenthesis is that the last one of `written` closes.
fn opening_of_last(written: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut brackets = written.char_indices().rev().filter(|(_, c)| matches!(c, '(' | ')'));
    brackets.find_map(|(at, c)| {
        depth = if c == ')' { depth + 1 } else { depth.checked_sub(1)? };
        (depth == 0).then_some(at)
    }).filter(|_| written.ends_with(')'))
}

#[cfg(test)]
#[path = "function_types_test.rs"]
mod function_types_test;
