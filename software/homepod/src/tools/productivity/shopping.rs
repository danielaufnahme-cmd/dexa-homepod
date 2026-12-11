//! Voice tool: the shopping list.

use serde_json::{json, Value};

use crate::services;
use crate::services::lists;
use crate::tools::async_trait_shim::BoxFuture;
use crate::tools::{Tool, ToolCtx};

pub struct ShoppingListTool;
impl Tool for ShoppingListTool {
    fn spec(&self) -> Value {
        json!({
            "name": "shopping_list",
            "description": "Manage the local-first shopping list: add items, add ingredients from the active recipe, list, remove, clear, or optionally export to PC Dexa.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["add", "add_recipe_ingredients", "list", "remove", "clear", "export"]
                    },
                    "item": { "type": "string", "description": "Single item to add or remove by name" },
                    "items": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Multiple items to add"
                    },
                    "id": { "type": "integer", "description": "Item ID to remove" },
                    "destination": {
                        "type": "string",
                        "enum": ["pc"],
                        "description": "Optional export target when action is export"
                    }
                },
                "required": ["action"]
            }
        })
    }

    fn call(&self, ctx: ToolCtx, input: Value) -> BoxFuture<'static, anyhow::Result<String>> {
        Box::pin(async move {
            let state = services::state_or_init(&ctx);
            let action = input.get("action").and_then(Value::as_str).unwrap_or("");
            match action {
                "add" => {
                    let mut to_add: Vec<String> = Vec::new();
                    if let Some(one) = input.get("item").and_then(Value::as_str) {
                        to_add.push(one.to_string());
                    }
                    if let Some(arr) = input.get("items").and_then(Value::as_array) {
                        for v in arr {
                            if let Some(s) = v.as_str() {
                                to_add.push(s.to_string());
                            }
                        }
                    }
                    anyhow::ensure!(!to_add.is_empty(), "Provide item or items to add");
                    let added = state.lists.add_shopping(&to_add)?;
                    if added.is_empty() {
                        Ok("Those items are already on the shopping list.".into())
                    } else {
                        let names: Vec<&str> = added.iter().map(|i| i.text.as_str()).collect();
                        Ok(format!("Added to shopping list: {}.", names.join(", ")))
                    }
                }
                "add_recipe_ingredients" => {
                    let active = state
                        .recipe
                        .current()
                        .ok_or_else(|| anyhow::anyhow!("No recipe is currently open."))?;
                    let added = state.lists.add_shopping(&active.recipe.ingredients)?;
                    Ok(format!(
                        "Added {} ingredient(s) from '{}' to your shopping list.",
                        added.len(),
                        active.recipe.title
                    ))
                }
                "list" => Ok(state.lists.format_shopping()),
                "remove" => {
                    let id = input.get("id").and_then(Value::as_u64);
                    let item = input.get("item").and_then(Value::as_str);
                    if state.lists.remove_shopping(id, item)? {
                        Ok("Removed from shopping list.".into())
                    } else {
                        Ok("No matching item found on the shopping list.".into())
                    }
                }
                "clear" => {
                    let n = state.lists.clear_shopping()?;
                    Ok(format!("Cleared {n} item(s) from the shopping list."))
                }
                "export" => {
                    let body = state.lists.format_shopping();
                    let dest = input.get("destination").and_then(Value::as_str);
                    lists::export_text(
                        &ctx.config,
                        dest,
                        "export_shopping_list",
                        "Shopping List",
                        &body,
                    )
                    .await
                }
                other => anyhow::bail!("Unknown shopping_list action '{other}'"),
            }
        })
    }
}
