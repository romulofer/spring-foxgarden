//! The values an expression with branches may give, as `if`, `when`, `try`,
//! `switch` and `?:` do, and those a function may return.

use fg_extension::{Walk, walk_tree};
use tree_sitter::Node;

use crate::identifier_type::last_child;

/// What the branches of `value` give, `None` when it has none or not each gives
/// a value. Those that leave instead, by a `return` or a `throw`, are left out.
pub(crate) fn values_of_branches<'a>(value: Node<'a>, source: &str) -> Option<Vec<Node<'a>>> {
    let children = |node: Node<'a>| {
        let mut cursor = node.walk();
        node.named_children(&mut cursor).filter(|child| !child.is_extra()).collect::<Vec<_>>()
    };
    let branches: Vec<Node> = match value.kind() {
        "ternary_expression" => ["consequence", "alternative"].into_iter().filter_map(|name| value.child_by_field_name(name)).collect(),
        "if_expression" => {
            let condition = value.child_by_field_name("condition")?;
            let branches: Vec<Node> = children(value).into_iter().filter(|part| *part != condition).collect();
            // Without an `else` it is a statement.
            Some(branches).filter(|branches| branches.len() == 2)?
        }
        "when_expression" => children(value).into_iter().filter(|entry| entry.kind() == "when_entry").filter_map(last_child).collect(),
        "try_expression" => {
            let blocks = children(value).into_iter().filter(|part| part.kind() != "finally_block");
            blocks.filter_map(|part| if part.kind() == "catch_block" { last_child(part) } else { Some(part) }).collect()
        }
        "switch_expression" => return Some(values_of_switch(value.child_by_field_name("body")?, source)),
        _ => return None,
    };
    let last = |branch: Node<'a>| if branch.kind() == "block" { last_child(branch) } else { Some(branch) };
    Some(branches.into_iter().filter_map(last).filter(|value| is_a_value(*value, source)).collect())
}

fn values_of_switch<'a>(body: Node<'a>, source: &str) -> Vec<Node<'a>> {
    let mut values = Vec::new();
    walk_tree(body, |node, _| {
        match node.kind() {
            "yield_statement" => values.extend(last_child(node)),
            "expression_statement" if node.parent().is_some_and(|rule| rule.kind() == "switch_rule") => values.extend(last_child(node)),
            // Its own `yield`s are not this one's.
            "switch_expression" | "lambda_expression" | "class_body" => return Walk::Skip,
            _ => return Walk::Descend,
        }
        Walk::Skip
    });
    values.retain(|value| is_a_value(*value, source));
    values
}

/// What the lambda `function` may return: each of its `return`s, and in Kotlin
/// what it ends with. Those of a lambda in it are not its own.
pub(crate) fn returned_values<'a>(function: Node<'a>, source: &str) -> Vec<Node<'a>> {
    let mut values = Vec::new();
    let body = match function.kind() {
        "lambda_expression" => function.child_by_field_name("body"),
        _ => Some(function),
    };
    let Some(body) = body else { return values };
    if function.kind() == "lambda_expression" && body.kind() != "block" {
        values.push(body);
    } else {
        walk_tree(body, |node, _| {
            let is_labelled = || node.child_by_field_name("label").is_some();
            match node.kind() {
                "return_statement" => values.extend(last_child(node)),
                "return_expression" if is_labelled() => {
                    let label = node.child_by_field_name("label");
                    values.extend(last_child(node).filter(|value| Some(*value) != label));
                }
                "lambda_expression" | "lambda_literal" | "class_body" | "function_declaration" if node != body => return Walk::Skip,
                _ => {}
            }
            Walk::Descend
        });
        if function.kind() == "lambda_literal" {
            let last = last_child(function).filter(|last| !matches!(last.kind(), "lambda_parameters" | "return_expression"));
            values.extend(last);
        }
    }
    values.retain(|value| is_a_value(*value, source));
    values
}

fn is_a_value(node: Node, source: &str) -> bool {
    let leaves = matches!(node.kind(), "return_expression" | "throw_expression" | "throw_statement");
    !leaves && !matches!(&source[node.byte_range()], "null" | "break" | "continue")
}

#[cfg(test)]
#[path = "branches_test.rs"]
mod branches_test;
