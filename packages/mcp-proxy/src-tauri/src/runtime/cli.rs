//! Native maintenance commands; never dispatch arbitrary DSH profiles.
use crate::RuntimeError;
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Help,
    Start,
    Stop,
    Install,
    Uninstall,
    Associate(String),
}
pub(crate) fn parse(args: &[String]) -> Result<Command, RuntimeError> {
    let mut command = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let next = match arg.as_str() {
            "--config" => {
                if args
                    .next()
                    .is_none_or(|v| v.is_empty() || v.starts_with("--"))
                {
                    return Err(RuntimeError::InvalidSettings);
                }
                continue;
            }
            "--profile" => {
                if args.next().is_none_or(|v| v != "mcp-proxy") {
                    return Err(RuntimeError::InvalidSettings);
                }
                continue;
            }
            "--help" | "-h" => Command::Help,
            "--start" => Command::Start,
            "--stop" => Command::Stop,
            "--install" => Command::Install,
            "--uninstall" => Command::Uninstall,
            "--associate" => {
                let uri = args.next().ok_or(RuntimeError::InvalidSettings)?;
                crate::activation::parse_activation(uri)?;
                Command::Associate(uri.clone())
            }
            _ if arg.starts_with("--config=") && arg.len() > 9 => continue,
            _ => return Err(RuntimeError::InvalidSettings),
        };
        if command.replace(next).is_some() {
            return Err(RuntimeError::InvalidSettings);
        }
    }
    command.ok_or(RuntimeError::InvalidSettings)
}
pub(crate) async fn run(mut launch: crate::host::Launch) -> Result<(), RuntimeError> {
    let command = parse(&launch.args)?;
    let options = crate::host::options(&launch)?;
    match command {
        Command::Help => {
            println!("mcp-proxy [--config <file>] [--start|--stop|--associate <uri>|--install|--uninstall|--help]");
            Ok(())
        }
        Command::Stop => {
            let (identity, _) = crate::host::status(&options, &launch.executable, None).await?;
            crate::host::stop_service(&options, &launch.executable, &identity).await
        }
        Command::Install | Command::Uninstall => {
            let remove = command == Command::Uninstall;
            let exe = launch.executable;
            tokio::task::spawn_blocking(move || crate::uri::install(&options, &exe, remove))
                .await
                .map_err(|_| RuntimeError::Unavailable)?
        }
        Command::Start | Command::Associate(_) => {
            let uri = if let Command::Associate(uri) = command {
                Some(uri)
            } else {
                None
            };
            // Activation has one dispatch site; startup must not replay it.
            launch.args.retain(|arg| !arg.starts_with("mcp-proxy:"));
            launch.register_protocol = false;
            let host = crate::host::Host::new(launch, std::sync::Arc::new(|_, _| {}))?;
            if let Err(error) = host.start().await {
                host.close().await?;
                return Err(error);
            }
            if let Some(uri) = uri {
                if !host.activate_checked(&uri).await? {
                    return Err(RuntimeError::Unavailable);
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_one_maintenance_operation_and_the_current_profile() {
        for input in [
            vec!["--start", "--stop"],
            vec!["--profile", "another", "--stop"],
            vec!["--associate"],
            vec!["--config"],
            vec!["--unknown"],
        ] {
            assert_eq!(
                parse(&input.into_iter().map(str::to_owned).collect::<Vec<_>>()),
                Err(RuntimeError::InvalidSettings)
            );
        }
        assert_eq!(
            parse(&["--config=./s.json".into(), "--stop".into()]),
            Ok(Command::Stop)
        );
        assert_eq!(
            parse(&["--profile".into(), "mcp-proxy".into(), "--help".into()]),
            Ok(Command::Help)
        );
    }
}
