pub fn with_home_as_tilde(directory: &str, home: &str) -> String {
    let Some(rest) = directory.strip_prefix(home) else {
        return directory.to_string();
    };
    let is_inside = rest.is_empty() || rest.starts_with('/');
    if !is_inside {
        return directory.to_string();
    }
    format!("~{rest}")
}

#[cfg(test)]
mod tests {
    use super::with_home_as_tilde;

    #[test]
    fn only_the_home_folder_and_what_is_inside_it_become_a_tilde() {
        let home = "/Users/lucas";
        let cases = [
            ("/Users/lucas", "~"),
            ("/Users/lucas/code/sentry", "~/code/sentry"),
            ("/Users/lucasx/code", "/Users/lucasx/code"),
            ("/workspace/sentry", "/workspace/sentry"),
        ];
        for (directory, shown) in cases {
            assert_eq!(with_home_as_tilde(directory, home), shown, "{directory}");
        }
    }
}
