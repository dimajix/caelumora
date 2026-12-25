//! The `calculator` component: a function that evaluates mathematical expressions.

use crate::{texts_of, NAMESPACE};
use async_trait::async_trait;
use caelumora_api::component::{ComponentFacets, ComponentKind, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::function::{
    FixedFunctions, Function, FunctionError, FunctionProvider, FunctionResult,
};
use caelumora_api::operation::{self, described, tool_text, Operation};
use caelumora_domain::operation::{Accesses, OperationDescription, Parameter, Parameters};
use caelumora_domain::prompt_catalogue::{PromptCatalogue, PromptError, PromptTexts};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

pub const CALCULATOR_KIND: &str = "calculator";

/// The name of its function, as a model calls it and a person gives it.
const CALCULATE_NAME: &str = "calculate";

/// The function `calculate`, which evaluates a mathematical expression.
///
/// What it takes is what `nanoexpr` evaluates in `f64`: the four operations, `%`, powers with
/// `^`, parentheses, the constants `pi` and `e`, and the usual functions. An expression without a
/// finite result - a division by zero, a value outside a function's domain, an overflow - fails
/// as one it cannot read does, and so does one beyond the limits of `nanoexpr`'s evaluator: more
/// than 8 arguments to a function (`max`, `min`), more than 32 levels of nesting.
#[derive(Debug)]
struct CalculateFunction {
    description: OperationDescription,
}

impl Operation for CalculateFunction {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Function for CalculateFunction {
    async fn call(&self, arguments: &Value) -> FunctionResult<Value> {
        #[derive(Deserialize)]
        struct Expression {
            expression: String,
        }
        let Expression { expression } = operation::arguments(self.description(), arguments)?;
        let result = nanoexpr::evaluate::<f64>(&expression)
            .map_err(|e| FunctionError::Failed(format!("Failed to evaluate expression: {}", e)))?;
        Ok(Value::from(result))
    }

    /// The result as a person writes a number: a whole one without a fraction (`4`), any other as
    /// it is (`2.5`).
    fn tell(&self, value: &Value) -> String {
        match value.as_f64() {
            Some(number) if number.fract() == 0.0 && number.abs() < WHOLE_BELOW => {
                format!("{number:.0}")
            }
            _ => value.to_string(),
        }
    }
}

/// Below which a whole result is told without a fraction: what an `f64` holds as a whole number
/// exactly, 2^53.
const WHOLE_BELOW: f64 = 9_007_199_254_740_992.0;

/// The functions of the component, their texts from `prompts`.
///
/// # Errors
/// `PromptError` if one of them cannot be had.
fn functions(prompts: &PromptTexts) -> Result<FixedFunctions, PromptError> {
    let calculate = CalculateFunction {
        description: described(
            prompts,
            NAMESPACE,
            CALCULATOR_KIND,
            OperationDescription {
                summary: Some("Works out an arithmetic expression.".to_string()),
                parameters: Parameters::new([Parameter::required("expression")]),
                accesses: Accesses::Declared(Vec::new()),
                ..OperationDescription::new(OperationName::of_tool_name(CALCULATE_NAME))
            },
            (),
        )?,
    };
    Ok(FixedFunctions::new(
        tool_text(prompts, NAMESPACE, CALCULATOR_KIND, "description", ())?,
        vec![Arc::new(calculate)],
    ))
}

/// Registers the component kind `calculator`.
///
/// # Errors
/// `RegisteredTwice` if it is registered already.
pub(crate) fn register(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    kinds.register_async(
        ComponentKind::new(CALCULATOR_KIND)
            .uses::<PromptCatalogue>()
            .provides::<dyn FunctionProvider>(),
        |_descriptor, context| async move {
            let texts = texts_of(&context)?;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn FunctionProvider>(Arc::new(functions(&texts)?));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{function_named, prompts};
    use serde_json::json;
    use std::f64::consts::{E, PI};

    #[tokio::test]
    async fn it_evaluates_each_kind_of_expression_its_description_names() {
        let calculate = function_named(&functions(&prompts()).unwrap(), CALCULATE_NAME);
        let cases = vec![
            // The examples of the description of `expression`.
            ("2 + 2", 4.0),
            ("sin(pi/2)", 1.0),
            ("exp(1)", E),
            // The operations, with their precedences.
            ("10 / 4 - 2 * 3", -3.5),
            ("10 % 3", 1.0),
            ("2 * (3 + 4)", 14.0),
            ("2^3^2", 512.0),
            ("-2^2", -4.0),
            ("1.5e3", 1500.0),
            // The constants and functions.
            ("pi", PI),
            ("ln(e)", 1.0),
            ("cos(0) + sqrt(16) + abs(-3)", 8.0),
            ("max(1, 2, 3) + atan2(0, 1)", 3.0),
        ];
        for (expr, expected) in cases {
            let result = calculate.call(&json!({ "expression": expr })).await.unwrap();
            let val = result.as_f64().unwrap();
            assert!(
                (val - expected).abs() < 1e-10,
                "Expression {} failed: expected {}, got {}",
                expr,
                expected,
                val
            );
        }
    }

    #[tokio::test]
    async fn an_expression_unreadable_or_without_a_finite_result_fails() {
        let calculate = function_named(&functions(&prompts()).unwrap(), CALCULATE_NAME);
        let too_deep = format!("{}1{}", "(".repeat(33), ")".repeat(33));
        let cases = [
            // Unreadable.
            "invalid",
            "2 +",
            "(1 + 2",
            "foo(1)",
            "sqrt(1, 2)",
            // Without a finite result.
            "1 / 0",
            "sqrt(-1)",
            "ln(0)",
            "exp(1000)",
            // Beyond the evaluator's limits.
            "max(1, 2, 3, 4, 5, 6, 7, 8, 9)",
            &too_deep,
        ];
        for expr in cases {
            let result = calculate.call(&json!({ "expression": expr })).await;
            assert!(
                matches!(result, Err(FunctionError::Failed(_))),
                "Expression {} should fail, got {:?}",
                expr,
                result
            );
        }
        assert!(
            matches!(calculate.call(&json!({})).await, Err(FunctionError::InvalidArguments(_))),
            "no expression: arguments it cannot use"
        );
    }

    /// Issue 667: a calculation touches nothing, and runs beside any call.
    #[test]
    fn a_calculation_touches_nothing() {
        let calculate = function_named(&functions(&prompts()).unwrap(), CALCULATE_NAME);
        assert_eq!(calculate.description().accesses, Accesses::Declared(Vec::new()));
    }
}
