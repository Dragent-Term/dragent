//! Claude Code's task tools: newer versions add and change tasks one at a
//! time, the chat shows the list whole.

use dragent_acp::ToolCall;
use serde_json::Value;

use crate::chat::TaskItem;

#[derive(Default)]
pub struct TaskTools {
    /// Numbered from 1, as Claude Code does.
    tasks: Vec<Option<TaskItem>>,
}

impl TaskTools {
    /// The list after `call`, when that is a task tool.
    pub fn called(&mut self, call: &ToolCall) -> Option<Vec<TaskItem>> {
        // A subagent's list is its own.
        if call.parent.is_some() {
            return None;
        }
        let input = call.raw_input.as_ref()?;
        let field = |key: &str| input.get(key).and_then(Value::as_str).map(str::to_string);
        match call.name.as_str() {
            "TaskCreate" => {
                // All of the last list is done: this is a new one.
                let finished = |t: &Option<TaskItem>| t.as_ref().is_none_or(|t| t.status == "completed");
                if self.tasks.iter().all(finished) {
                    self.tasks.iter_mut().for_each(|t| *t = None);
                }
                self.tasks.push(Some(TaskItem {
                    text: field("subject")?,
                    status: "pending".into(),
                }));
            }
            "TaskUpdate" => {
                let number: usize = field("taskId")?.trim_start_matches('#').parse().ok()?;
                let slot = self.tasks.get_mut(number.checked_sub(1)?)?;
                if field("status").as_deref() == Some("deleted") {
                    *slot = None;
                } else if let Some(task) = slot {
                    task.text = field("subject").unwrap_or_else(|| task.text.clone());
                    task.status = field("status").unwrap_or_else(|| task.status.clone());
                }
            }
            _ => return None,
        }
        Some(self.tasks.iter().flatten().cloned().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(name: &str, input: Value) -> ToolCall {
        ToolCall {
            name: name.into(),
            raw_input: Some(input),
            ..ToolCall::default()
        }
    }

    #[test]
    fn tasks_made_one_by_one_read_as_a_list() {
        let mut tools = TaskTools::default();
        tools.called(&call("TaskCreate", json!({"subject": "Write"})));
        tools.called(&call("TaskCreate", json!({"subject": "Test"})));
        let list = tools.called(&call("TaskUpdate", json!({"taskId": "1", "status": "completed"}))).unwrap();
        let shown: Vec<(&str, &str)> = list.iter().map(|t| (t.text.as_str(), t.status.as_str())).collect();
        assert_eq!(shown, [("Write", "completed"), ("Test", "pending")]);
        let list = tools.called(&call("TaskUpdate", json!({"taskId": "2", "status": "deleted"}))).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(tools.called(&call("Bash", json!({"command": "ls"}))), None);
        // Numbers go on counting in the next list.
        assert_eq!(tools.called(&call("TaskCreate", json!({"subject": "Next"}))).unwrap().len(), 1);
        let list = tools.called(&call("TaskUpdate", json!({"taskId": "3", "status": "in_progress"}))).unwrap();
        assert_eq!(list[0].status, "in_progress");
    }
}
