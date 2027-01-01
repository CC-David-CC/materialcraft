use clap::Args;
use materialcraft_engine::nodes::pattern::PatternBudget;

use super::UsageError;

const BUDGET_ENV: &str = "MATERIALCRAFT_FXMAP_BUDGET";

/// How much work each FX-Map of a cook may take.
#[derive(Args, Debug)]
pub(crate) struct BudgetArgs {
    /// Allow each FX-Map this many times the ordinary work (1 to 256; else MATERIALCRAFT_FXMAP_BUDGET, else 1)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=i64::from(PatternBudget::MAX)))]
    fx_map_budget: Option<u32>,
}

impl BudgetArgs {
    /// The flag, else the variable. A blank variable counts as unset.
    pub(crate) fn resolve(&self) -> Result<PatternBudget, UsageError> {
        let multiple = match self.fx_map_budget {
            Some(multiple) => Some(multiple),
            None => match std::env::var_os(BUDGET_ENV) {
                Some(text) if !text.to_string_lossy().trim().is_empty() => {
                    Some(text.to_string_lossy().trim().parse().map_err(|_| UsageError::EnvironmentBudget)?)
                }
                _ => None,
            },
        };
        multiple.map_or(Ok(PatternBudget::default()), |multiple| PatternBudget::new(multiple).ok_or(UsageError::EnvironmentBudget))
    }
}
