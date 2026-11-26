//! Library crate used by `cli`, so the workspace has a real dependency edge.

pub fn greet(name: &str) -> String {
    format!("hello, {name}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn greets() {
        assert_eq!(super::greet("motus"), "hello, motus");
    }
}
