mod step;

use std::fmt;
pub use step::Step;

/// An ordered list of [`Step`]s: what an operation will do, before it does it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    steps: Vec<Step>,
}

impl Plan {
    /// An empty plan.
    pub fn new() -> Self {
        Self::default()
    }

    /// The steps, in execution order.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// The number of steps.
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// Whether the plan does nothing.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// This plan followed by `other`.
    #[must_use]
    pub fn then(mut self, other: Plan) -> Plan {
        self.steps.extend(other.steps);
        self
    }
}

impl From<Vec<Step>> for Plan {
    fn from(steps: Vec<Step>) -> Self {
        Self { steps }
    }
}

impl fmt::Display for Plan {
    /// One step per line, or "nothing to do".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.steps.is_empty() {
            return f.write_str("nothing to do");
        }
        for (index, step) in self.steps.iter().enumerate() {
            if index > 0 {
                writeln!(f)?;
            }
            write!(f, "{step}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> Step {
        Step::CreateDir { path: name.into() }
    }

    #[test]
    fn then_appends_in_order() {
        let plan = Plan::from(vec![dir("a")]).then(Plan::from(vec![dir("b")]));
        assert_eq!(plan.steps(), &[dir("a"), dir("b")]);
    }

    #[test]
    fn display_is_one_line_per_step() {
        let plan = Plan::from(vec![
            dir("a"),
            Step::WriteFile {
                path: "a/f".into(),
                content: "hi".into(),
                replace: true,
            },
        ]);
        assert_eq!(
            plan.to_string(),
            "create directory `a`\nreplace `a/f` (2 bytes)"
        );
    }

    #[test]
    fn empty_plan_says_so() {
        assert_eq!(Plan::new().to_string(), "nothing to do");
    }
}
