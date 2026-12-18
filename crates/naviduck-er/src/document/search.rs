#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchMatchMode {
    #[default]
    Contains,
    StartsWith,
    WholeWord,
    EndsWith,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchFilter {
    pub query: String,
    pub ignore_case: bool,
    pub mode: SearchMatchMode,
}

impl Default for SearchFilter {
    fn default() -> Self {
        Self {
            query: String::new(),
            ignore_case: true,
            mode: SearchMatchMode::Contains,
        }
    }
}

impl SearchFilter {
    pub fn matches(&self, candidate: &str) -> bool {
        let q = self.query.trim();
        if q.is_empty() {
            return true;
        }
        let (hay, needle) = if self.ignore_case {
            (candidate.to_lowercase(), q.to_lowercase())
        } else {
            (candidate.to_string(), q.to_string())
        };
        match self.mode {
            SearchMatchMode::Contains => hay.contains(&needle),
            SearchMatchMode::StartsWith => hay.starts_with(&needle),
            SearchMatchMode::EndsWith => hay.ends_with(&needle),
            SearchMatchMode::WholeWord => hay
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|word| word == needle),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_filter_modes_and_case_sensitivity() {
        let mut f = SearchFilter {
            query: "Order".into(),
            ..Default::default()
        };
        assert!(f.matches("customer_order_items"));

        f.ignore_case = false;
        assert!(!f.matches("customer_order_items"));
        assert!(f.matches("CustomerOrder"));

        f.ignore_case = true;
        f.mode = SearchMatchMode::StartsWith;
        assert!(f.matches("order_items"));
        assert!(!f.matches("my_order"));

        f.mode = SearchMatchMode::EndsWith;
        assert!(f.matches("my_order"));
        assert!(!f.matches("order_items"));

        f.mode = SearchMatchMode::WholeWord;
        assert!(!f.matches("my_order_items"));
        assert!(f.matches("my order items"));
        assert!(f.matches("order"));
    }
}
