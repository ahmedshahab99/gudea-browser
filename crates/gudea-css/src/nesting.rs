//! CSS Nesting selector expansion against a parent selector list.
//!
//! The parser keeps nested rules structurally and preserves the `&`
//! ([`crate::selector::SimpleSelector::Nesting`]) marker verbatim. This module
//! turns a nested rule's selector list into a concrete, `&`-free selector list
//! by substituting the parent selector, so the existing selector matcher can
//! handle nested rules without any special case.
//!
//! # Semantics implemented
//!
//! - Every `&` is replaced by the **whole** parent selector list. When the
//!   parent is a comma-separated list, the expansion is the cross product.
//! - Simple selectors in the same compound as `&` (e.g. the `:hover` in
//!   `&:hover`) are appended to the parent selector's *subject* compound.
//! - The combinator that led to `&` is preserved (`> &` keeps the child
//!   combinator), and the combinator after `&` is preserved (`& .child` keeps
//!   the descendant combinator).
//! - A nested selector with **no** `&` is treated as if prefixed with an
//!   implicit `& ` descendant combinator, per CSS Nesting.
//! - Multiple `&` markers in one complex selector (e.g. `& + &`) each expand
//!   against the parent list.
//!
//! # Non-goals (documented, not faked)
//!
//! - `&` inside functional pseudo-classes (`:is(&)`, `:not(&)`, …) is not
//!   substituted; a compound is only inspected at its top level.
//! - Multi-level expansion is achieved by expanding one level at a time as
//!   nested rules are walked (the result of an expansion contains no `&`);
//!   this module does not recursively resolve `&` inside its own output.
//! - `@scope` is not implemented.

use crate::selector::{Combinator, CompoundSelector, Selector, SelectorList, SimpleSelector};

/// One compound with the combinator that connects it to the previous one.
/// `None` is only valid for the first step.
#[derive(Clone, Debug)]
struct Step {
    combo: Option<Combinator>,
    compound: CompoundSelector,
}

fn to_steps(sel: &Selector) -> Vec<Step> {
    let mut steps = Vec::with_capacity(sel.rest.len() + 1);
    steps.push(Step {
        combo: None,
        compound: sel.first.clone(),
    });
    for (combo, compound) in &sel.rest {
        steps.push(Step {
            combo: Some(*combo),
            compound: compound.clone(),
        });
    }
    steps
}

fn from_steps(steps: &[Step]) -> Selector {
    let first = steps[0].compound.clone();
    let rest = steps[1..]
        .iter()
        .map(|s| {
            (
                s.combo.unwrap_or(Combinator::Descendant),
                s.compound.clone(),
            )
        })
        .collect();
    Selector { first, rest }
}

fn has_nesting(step: &Step) -> bool {
    step.compound
        .0
        .iter()
        .any(|s| matches!(s, SimpleSelector::Nesting))
}

/// Expand every `&` in `steps` against `parents`, returning all resulting
/// selector paths (the cross product of the parent list for each `&`).
///
/// This is an iterative depth-first expansion. The recursive form recursed
/// once per `&`-bearing compound, so a hostile selector such as `& & & …`
/// repeated a few hundred thousand times would overflow the call stack. The
/// explicit work stack below never grows the call stack, and it produces the
/// expansions in exactly the same order as the previous recursive
/// implementation (parents in list order, depth first).
fn expand_steps(steps: &[Step], parents: &[Vec<Step>]) -> Vec<Vec<Step>> {
    // Fast path: a single parent means there is no cross product at all, so
    // every `&`-bearing compound is simply replaced in place in one linear
    // pass. (The general path below copies a growing prefix per `&`, which is
    // quadratic when a hostile selector contains thousands of them.)
    if let [parent] = parents {
        let mut result: Vec<Step> = Vec::with_capacity(steps.len() + parent.len());
        for step in steps {
            if !has_nesting(step) {
                result.push(step.clone());
                continue;
            }
            // Other simple selectors sharing the compound with `&` belong on
            // the parent's subject compound: `&:hover` → `<parent>:hover`.
            let extra: Vec<SimpleSelector> = step
                .compound
                .0
                .iter()
                .filter(|s| !matches!(s, SimpleSelector::Nesting))
                .cloned()
                .collect();
            let mut p = parent.clone();
            if let Some(last) = p.last_mut() {
                last.compound.0.extend(extra);
            }
            // The combinator that led to `&` now leads into the parent
            // selector.
            if let Some(combo) = step.combo {
                if let Some(first) = p.first_mut() {
                    first.combo = Some(combo);
                }
            }
            result.extend(p);
        }
        return vec![result];
    }
    // A pending expansion: the already-built prefix and the index of the next
    // step in `steps` to process.
    let mut out: Vec<Vec<Step>> = Vec::new();
    let mut pending: Vec<(Vec<Step>, usize)> = vec![(Vec::new(), 0)];
    while let Some((prefix, next)) = pending.pop() {
        let k = match steps[next..].iter().position(has_nesting) {
            Some(offset) => next + offset,
            None => {
                // No further `&`: the rest of `steps` is final.
                let mut combined = prefix;
                combined.extend_from_slice(&steps[next..]);
                out.push(combined);
                continue;
            }
        };
        // Other simple selectors sharing the compound with `&` belong on the
        // parent's subject compound: `&:hover` → `<parent>:hover`.
        let extra: Vec<SimpleSelector> = steps[k]
            .compound
            .0
            .iter()
            .filter(|s| !matches!(s, SimpleSelector::Nesting))
            .cloned()
            .collect();
        // Push the parents in reverse so that the first parent is expanded
        // first (the depth-first order of the recursive implementation).
        let mut branch: Vec<(Vec<Step>, usize)> = Vec::with_capacity(parents.len());
        for parent in parents {
            let mut p = parent.clone();
            if let Some(last) = p.last_mut() {
                last.compound.0.extend(extra.iter().cloned());
            }
            // The combinator that led to `&` now leads into the parent
            // selector.
            if let Some(combo) = steps[k].combo {
                if let Some(first) = p.first_mut() {
                    first.combo = Some(combo);
                }
            }
            let mut built = prefix.clone();
            built.extend_from_slice(&steps[next..k]);
            built.extend(p);
            branch.push((built, k + 1));
        }
        pending.extend(branch.into_iter().rev());
    }
    out
}

/// Expand `child` against `parent`, returning a `&`-free selector list.
///
/// When `parent` is empty there is nothing to substitute against, so `child`
/// is returned unchanged (the caller should not register such a rule).
pub fn expand_selector_list(child: &SelectorList, parent: &SelectorList) -> SelectorList {
    if parent.0.is_empty() {
        return child.clone();
    }
    let parents: Vec<Vec<Step>> = parent.iter().map(to_steps).collect();
    let mut out = Vec::new();
    for c in child.iter() {
        let mut steps = to_steps(c);
        if !steps.iter().any(has_nesting) {
            // Implicit descendant nesting: `.child` → `& .child`.
            steps.insert(
                0,
                Step {
                    combo: None,
                    compound: CompoundSelector(vec![SimpleSelector::Nesting]),
                },
            );
            if steps.len() > 1 {
                steps[1].combo = Some(Combinator::Descendant);
            }
        }
        for expanded in expand_steps(&steps, &parents) {
            out.push(from_steps(&expanded));
        }
    }
    SelectorList(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selector::parse_selectors;

    fn expand(child: &str, parent: &str) -> String {
        expand_selector_list(
            &parse_selectors(child).unwrap(),
            &parse_selectors(parent).unwrap(),
        )
        .to_css()
    }

    #[test]
    fn bare_ampersand_is_replaced_by_parent() {
        assert_eq!(expand("&", ".parent"), ".parent");
        assert_eq!(expand("&", "div#x"), "div#x");
    }

    #[test]
    fn ampersand_with_descendant_child() {
        assert_eq!(expand("& .child", ".parent"), ".parent .child");
        assert_eq!(expand("& .child", ".a .b"), ".a .b .child");
    }

    #[test]
    fn ampersand_with_child_combinator() {
        assert_eq!(expand("& > a", ".parent"), ".parent > a");
        assert_eq!(expand("& + a", ".parent"), ".parent + a");
    }

    #[test]
    fn ampersand_on_the_right() {
        assert_eq!(expand(".parent &", ".scope"), ".parent .scope");
        assert_eq!(expand(".a > &", ".b"), ".a > .b");
    }

    #[test]
    fn extra_simples_join_parent_subject() {
        assert_eq!(expand("&:hover", ".parent"), ".parent:hover");
        assert_eq!(expand("&#id", ".a .b"), ".a .b#id");
        assert_eq!(expand("&.c", "div"), "div.c");
    }

    #[test]
    fn implicit_descendant_when_no_ampersand() {
        assert_eq!(expand(".child", ".parent"), ".parent .child");
        assert_eq!(expand("a", ".parent"), ".parent a");
    }

    #[test]
    fn parent_selector_list_makes_a_cross_product() {
        assert_eq!(expand("& .child", ".a, .b"), ".a .child, .b .child");
        assert_eq!(expand("&", ".a, .b"), ".a, .b");
    }

    #[test]
    fn child_selector_list_expands_each_entry() {
        assert_eq!(expand("& .x, & > .y", ".p"), ".p .x, .p > .y");
    }

    #[test]
    fn multiple_ampersands_expand_independently() {
        assert_eq!(expand("& &", ".p"), ".p .p");
        assert_eq!(expand("& + &", ".p"), ".p + .p");
    }

    #[test]
    fn expanded_selector_has_no_nesting_marker() {
        let expanded = expand_selector_list(
            &parse_selectors("& .child").unwrap(),
            &parse_selectors(".parent").unwrap(),
        );
        assert!(expanded.0.iter().all(|s| {
            s.first
                .0
                .iter()
                .all(|c| !matches!(c, SimpleSelector::Nesting))
                && s.rest
                    .iter()
                    .all(|(_, c)| c.0.iter().all(|x| !matches!(x, SimpleSelector::Nesting)))
        }));
    }

    #[test]
    fn specificity_of_expanded_selector_includes_parent() {
        let expanded = expand_selector_list(
            &parse_selectors("& .child").unwrap(),
            &parse_selectors("#p").unwrap(),
        );
        assert_eq!(expanded.specificity(), (1, 1, 0));
    }

    #[test]
    fn empty_parent_returns_child_unchanged() {
        let child = parse_selectors("& .child").unwrap();
        assert_eq!(expand_selector_list(&child, &SelectorList(vec![])), child);
    }
}
