//! [`Plane`] over `aws-sdk-bedrockagentcore`.

use async_trait::async_trait;
use aws_sdk_bedrockagentcore::Client;
use aws_sdk_bedrockagentcore::error::{ProvideErrorMetadata, SdkError};
use aws_sdk_bedrockagentcore::types::{
    CodeInterpreterStreamOutput, ContentBlock, InputContentBlock, ProgrammingLanguage,
    ToolArguments, ToolName,
};
use tokio::sync::OnceCell;

use crate::plane::{Plane, PlaneError, Polled, SessionInfo, ToolOutput, poll_until_done};

/// The real data plane. The client is built on first use from the default
/// credential chain, so a process that never acquires never needs credentials.
pub struct SdkPlane {
    region: Option<String>,
    client: OnceCell<Client>,
}

impl SdkPlane {
    pub fn new(region: Option<String>) -> Self {
        Self {
            region,
            client: OnceCell::new(),
        }
    }

    async fn client(&self) -> &Client {
        self.client
            .get_or_init(|| async {
                let mut loader = aws_config::defaults(aws_config::BehaviorVersion::latest());
                if let Some(region) = &self.region {
                    loader = loader.region(aws_config::Region::new(region.clone()));
                }
                Client::new(&loader.load().await)
            })
            .await
    }

    async fn invoke(
        &self,
        interpreter: &str,
        session: &str,
        tool: ToolName,
        arguments: ToolArguments,
    ) -> Result<ToolOutput, PlaneError> {
        Ok(self
            .invoke_raw(interpreter, session, tool, arguments)
            .await?
            .output)
    }

    async fn invoke_raw(
        &self,
        interpreter: &str,
        session: &str,
        tool: ToolName,
        arguments: ToolArguments,
    ) -> Result<Raw, PlaneError> {
        let client = self.client().await;
        let mut stream = client
            .invoke_code_interpreter()
            .code_interpreter_identifier(interpreter)
            .session_id(session)
            .name(tool)
            .arguments(arguments)
            .send()
            .await
            .map_err(classify)?
            .stream;
        let mut out = Raw::default();
        loop {
            match stream.recv().await {
                Ok(Some(CodeInterpreterStreamOutput::Result(result))) => merge(&mut out, &result),
                Ok(Some(_)) => {}
                Ok(None) => return Ok(out),
                Err(e) => return Err(classify(e)),
            }
        }
    }
}

/// A tool answer plus the task fields `startCommandExecution` and `getTask` use.
#[derive(Default)]
struct Raw {
    output: ToolOutput,
    task_id: Option<String>,
    task_status: Option<String>,
}

/// Fold one result event into the output.
fn merge(raw: &mut Raw, result: &aws_sdk_bedrockagentcore::types::CodeInterpreterResult) {
    let out = &mut raw.output;
    out.is_error |= result.is_error().unwrap_or(false);
    if out.message.is_empty() {
        if let Some(ContentBlock {
            text: Some(text), ..
        }) = result.content().first()
        {
            out.message = text.clone();
        }
    }
    if let Some(s) = result.structured_content() {
        out.stdout.push_str(s.stdout().unwrap_or_default());
        out.stderr.push_str(s.stderr().unwrap_or_default());
        out.exit_code = s.exit_code().or(out.exit_code);
        raw.task_id = s.task_id().map(String::from).or(raw.task_id.take());
        raw.task_status = s
            .task_status()
            .map(|t| t.as_str().to_string())
            .or(raw.task_status.take());
    }
}

/// The service's errors by what the backend does about them.
fn classify<E, R>(error: SdkError<E, R>) -> PlaneError
where
    E: ProvideErrorMetadata + std::error::Error + 'static,
    R: std::fmt::Debug,
{
    let code = error.code().unwrap_or("").to_string();
    let text = format!(
        "{}",
        aws_sdk_bedrockagentcore::error::DisplayErrorContext(&error)
    );
    match code.as_str() {
        "ResourceNotFoundException" => PlaneError::NotFound(text),
        "ThrottlingException" | "ServiceQuotaExceededException" | "ServiceException" => {
            PlaneError::Throttled(text)
        }
        _ => PlaneError::Other(text),
    }
}

#[async_trait]
impl Plane for SdkPlane {
    async fn start(
        &self,
        interpreter: &str,
        name: &str,
        timeout_secs: i32,
    ) -> Result<String, PlaneError> {
        let out = self
            .client()
            .await
            .start_code_interpreter_session()
            .code_interpreter_identifier(interpreter)
            .name(name)
            .session_timeout_seconds(timeout_secs)
            .send()
            .await
            .map_err(classify)?;
        Ok(out.session_id)
    }

    async fn stop(&self, interpreter: &str, session: &str) -> Result<(), PlaneError> {
        self.client()
            .await
            .stop_code_interpreter_session()
            .code_interpreter_identifier(interpreter)
            .session_id(session)
            .send()
            .await
            .map(|_| ())
            .map_err(classify)
    }

    async fn describe(&self, interpreter: &str, session: &str) -> Result<SessionInfo, PlaneError> {
        let out = self
            .client()
            .await
            .get_code_interpreter_session()
            .code_interpreter_identifier(interpreter)
            .session_id(session)
            .send()
            .await
            .map_err(classify)?;
        Ok(SessionInfo {
            name: out.name().unwrap_or_default().to_string(),
            created_at_unix: out.created_at().secs(),
            timeout_secs: i64::from(out.session_timeout_seconds().unwrap_or(0)),
            ready: out.status().is_some_and(|s| s.as_str() == "READY"),
        })
    }

    async fn command(
        &self,
        interpreter: &str,
        session: &str,
        command: &str,
    ) -> Result<ToolOutput, PlaneError> {
        let args = ToolArguments::builder().command(command).build();
        self.invoke(interpreter, session, ToolName::ExecuteCommand, args)
            .await
    }

    async fn command_task(
        &self,
        interpreter: &str,
        session: &str,
        command: &str,
    ) -> Result<ToolOutput, PlaneError> {
        let args = ToolArguments::builder().command(command).build();
        let started = self
            .invoke_raw(interpreter, session, ToolName::StartCommandExecution, args)
            .await?;
        let task = started
            .task_id
            .ok_or_else(|| PlaneError::Other("startCommandExecution returned no task id".into()))?;
        poll_until_done(|| async {
            let args = ToolArguments::builder().task_id(&task).build();
            let got = self
                .invoke_raw(interpreter, session, ToolName::GetTask, args)
                .await?;
            match got.task_status.as_deref() {
                Some("submitted" | "working") => Ok(Polled::Running),
                Some("canceled") => Err(PlaneError::NotFound("the task was canceled".into())),
                _ => Ok(Polled::Finished(got.output)),
            }
        })
        .await
    }

    async fn code(
        &self,
        interpreter: &str,
        session: &str,
        code: &str,
    ) -> Result<ToolOutput, PlaneError> {
        let args = ToolArguments::builder()
            .language(ProgrammingLanguage::Python)
            .code(code)
            .build();
        self.invoke(interpreter, session, ToolName::ExecuteCode, args)
            .await
    }

    async fn write_text(
        &self,
        interpreter: &str,
        session: &str,
        path: &str,
        text: &str,
    ) -> Result<(), PlaneError> {
        let block = InputContentBlock::builder()
            .path(path)
            .text(text)
            .build()
            .map_err(|e| PlaneError::Other(e.to_string()))?;
        let args = ToolArguments::builder().content(block).build();
        let out = self
            .invoke(interpreter, session, ToolName::WriteFiles, args)
            .await?;
        if out.is_error {
            return Err(PlaneError::Other(format!("writeFiles: {}", out.message)));
        }
        Ok(())
    }
}
