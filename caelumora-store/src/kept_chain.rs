//! The rule by which a store takes in the nodes a chain of a state added (issues 379, 380, 394):
//! from where it keeps the chain up to on, each right after the last. A store keeps a chain by
//! position, not as a `Transcript`, which makes a digest unique: a transcript dedupes only within
//! what it holds, so that it may add an entry a second time whose first it no longer holds; the
//! same digest names the same content after the same predecessors, and the store keeps both.

use caelumora_domain::chain::{Node, Position};

/// The nodes of `entries` - what a chain added since it was stored - that a store keeping it up to
/// the position `end` takes in: those from `end` on, each right after the last. A node before `end`
/// is there already - stored by a put its holder did not learn had succeeded - and stays as it is,
/// since a node never changes once stored (issue 394).
///
/// # Errors
/// If a node lies past the one after the last.
pub fn new_nodes<E>(end: Position, entries: Vec<Node<E>>) -> Result<Vec<Node<E>>, String> {
    let added: Vec<Node<E>> = entries.into_iter().filter(|node| node.seq >= end).collect();
    let mut next = end;
    for node in &added {
        if node.seq != next {
            return Err(format!(
                "an entry at position {} after the one after the last, {}",
                node.seq, next
            ));
        }
        next = next.next();
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::digest;

    fn node(seq: u64, label: &str) -> Node<String> {
        serde_json::from_value(serde_json::json!({ "seq": seq, "digest": digest::prompt(label), "parent": null, "entry": label })).unwrap()
    }

    /// A node a store holds already stays as it is, a node after the one after the last is
    /// refused.
    #[test]
    fn a_store_takes_in_the_nodes_from_its_end_on() {
        let end = Position::new(2);
        let added = new_nodes(end, vec![node(1, "b"), node(2, "a"), node(3, "c")]).unwrap();
        assert_eq!(
            added.iter().map(|n| n.seq.get()).collect::<Vec<_>>(),
            [2, 3],
            "the one before its end there already"
        );
        assert!(new_nodes(end, vec![node(4, "c")]).is_err(), "past the one after the last");
    }
}
