//! The two tools of the agent. Both only read.

use std::{ops::RangeInclusive, time::Duration};

use async_trait::async_trait;
use paigasus_helikon_core::{Tool, ToolContext, ToolEffect, ToolError, ToolOutput};
use serde_json::{json, Value};

/// The limits of the argument `seconds` of the tool `wait`.
const WAIT_SECONDS: RangeInclusive<u64> = 1..=900;

fn invalid(message: impl Into<String>) -> ToolError {
    ToolError::InvalidArgs {
        schema_errors: vec![message.into()],
    }
}

/// Adds whole numbers.
pub struct Add {
    schema: Value,
}

impl Default for Add {
    fn default() -> Self {
        Self {
            schema: json!({
                "type": "object",
                "properties": {"numbers": {"type": "array", "items": {"type": "integer"}}},
                "required": ["numbers"],
                "additionalProperties": false,
            }),
        }
    }
}

#[async_trait]
impl Tool<()> for Add {
    fn name(&self) -> &str {
        "add"
    }

    fn description(&self) -> &str {
        "Adds whole numbers."
    }

    fn schema(&self) -> &Value {
        &self.schema
    }

    fn effect(&self) -> ToolEffect {
        ToolEffect::ReadOnly
    }

    async fn invoke(&self, _ctx: &ToolContext<()>, args: Value) -> Result<ToolOutput, ToolError> {
        let numbers = args["numbers"]
            .as_array()
            .ok_or_else(|| invalid("`numbers` must be an array"))?;
        let mut sum = 0_i64;
        for number in numbers {
            let number = number
                .as_i64()
                .ok_or_else(|| invalid("each number must be a 64-bit whole number"))?;
            sum = sum
                .checked_add(number)
                .ok_or_else(|| invalid("the sum is too large"))?;
        }
        Ok(ToolOutput::new(json!(sum)))
    }
}

/// Waits and sends no event. It shows how a client and a proxy handle a quiet run.
pub struct Wait {
    schema: Value,
}

impl Default for Wait {
    fn default() -> Self {
        Self {
            schema: json!({
                "type": "object",
                "properties": {"seconds": {
                    "type": "integer",
                    "minimum": WAIT_SECONDS.start(),
                    "maximum": WAIT_SECONDS.end(),
                }},
                "required": ["seconds"],
                "additionalProperties": false,
            }),
        }
    }
}

#[async_trait]
impl Tool<()> for Wait {
    fn name(&self) -> &str {
        "wait"
    }

    fn description(&self) -> &str {
        "Waits for a number of seconds, from 1 to 900. It changes nothing."
    }

    fn schema(&self) -> &Value {
        &self.schema
    }

    fn effect(&self) -> ToolEffect {
        ToolEffect::ReadOnly
    }

    async fn invoke(&self, ctx: &ToolContext<()>, args: Value) -> Result<ToolOutput, ToolError> {
        let seconds = args["seconds"]
            .as_u64()
            .filter(|seconds| WAIT_SECONDS.contains(seconds))
            .ok_or_else(|| invalid("`seconds` must be a whole number from 1 to 900"))?;
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(seconds)) => {
                Ok(ToolOutput::new(json!(format!("waited {seconds} seconds"))))
            }
            () = ctx.cancel().cancelled() => Err(ToolError::Denied {
                reason: "the run stopped".to_owned(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use paigasus_helikon_core::RunContext;
    use tokio::time::Instant;

    use super::*;

    async fn call(tool: &dyn Tool<()>, args: Value) -> Result<Value, ToolError> {
        let ctx = RunContext::ephemeral(()).to_tool_context();
        tool.invoke(&ctx, args).await.map(|output| output.content)
    }

    #[tokio::test]
    async fn add_gives_the_sum() {
        let add = Add::default();
        for (numbers, sum) in [(json!([]), 0), (json!([2, 3]), 5), (json!([-7, 3]), -4)] {
            let result = call(&add, json!({"numbers": numbers})).await.unwrap();
            assert_eq!(result, json!(sum));
        }
    }

    #[tokio::test]
    async fn add_refuses_wrong_arguments_and_an_overflow() {
        for args in [
            json!({}),
            json!({"numbers": 5}),
            json!({"numbers": [1, "2"]}),
            json!({"numbers": [1.5]}),
            json!({"numbers": [i64::MAX, 1]}),
        ] {
            let result = call(&Add::default(), args.clone()).await;
            assert!(
                matches!(result, Err(ToolError::InvalidArgs { .. })),
                "{args}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn wait_accepts_the_limits_and_waits_for_the_full_time() {
        for seconds in [1, 900] {
            let start = Instant::now();
            call(&Wait::default(), json!({"seconds": seconds}))
                .await
                .unwrap();
            assert_eq!(start.elapsed().as_secs(), seconds);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn wait_refuses_other_values_and_does_not_wait() {
        let start = Instant::now();
        for args in [
            json!({}),
            json!({"seconds": 0}),
            json!({"seconds": 901}),
            json!({"seconds": -1}),
            json!({"seconds": 1.5}),
            json!({"seconds": "10"}),
        ] {
            let result = call(&Wait::default(), args.clone()).await;
            assert!(
                matches!(result, Err(ToolError::InvalidArgs { .. })),
                "{args}"
            );
        }
        assert!(start.elapsed().is_zero());
    }

    #[tokio::test(start_paused = true)]
    async fn wait_ends_when_the_run_stops() {
        let ctx = RunContext::ephemeral(()).to_tool_context();
        ctx.cancel().cancel();
        let start = Instant::now();
        assert!(Wait::default()
            .invoke(&ctx, json!({"seconds": 900}))
            .await
            .is_err());
        assert!(start.elapsed().is_zero());
    }
}
