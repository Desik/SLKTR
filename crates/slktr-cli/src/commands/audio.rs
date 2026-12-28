//! `audio`: devices, streams and channel routing of the running app.

use super::Context;
use crate::cli::{AudioCommand, AudioSetArgs};
use crate::error::CliResult;
use slktr_ipc::protocol::{
    AudioDevices, AudioDevicesParams, AudioSet, AudioSetParams, AudioStatus, AudioStatusParams,
};

pub fn audio(ctx: &Context, command: &AudioCommand) -> CliResult {
    match command {
        AudioCommand::Devices { refresh } => {
            let params = AudioDevicesParams { refresh: *refresh };
            ctx.out.emit(&ctx.call::<AudioDevices>(&params)?)
        }
        AudioCommand::Status => ctx
            .out
            .emit(&ctx.call::<AudioStatus>(&AudioStatusParams {})?),
        AudioCommand::Set(args) => ctx.out.emit(&ctx.call::<AudioSet>(&set_params(args))?),
    }
}

fn set_params(args: &AudioSetArgs) -> AudioSetParams {
    AudioSetParams {
        output_device: args.output_device.clone(),
        sample_rate: args.sample_rate,
        buffer_frames: args.buffer_frames,
        master_pair: args.master_pair.clone(),
        cue_pair: args.cue_pair.clone(),
        cue_device: args.cue_device.clone(),
        booth_pair: args.booth_pair.clone(),
        booth_device: args.booth_device.clone(),
        booth_gain_db: args.booth_gain_db,
        deck_a_input_device: args.deck_a_input_device.clone(),
        deck_a_input_pair: args.deck_a_input_pair.clone(),
        deck_b_input_device: args.deck_b_input_device.clone(),
        deck_b_input_pair: args.deck_b_input_pair.clone(),
        mic_input_device: args.mic_input_device.clone(),
        mic_input_pair: args.mic_input_pair.clone(),
        force: args.force.then_some(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Command};
    use clap::Parser;
    use serde_json::json;

    /// The parameters `audio <line>` sends.
    fn set(line: &str) -> Result<serde_json::Value, clap::Error> {
        let args = ["slktr-cli", "audio"]
            .into_iter()
            .chain(line.split_whitespace());
        match Cli::try_parse_from(args)?.command {
            Command::Audio(AudioCommand::Set(args)) => {
                Ok(serde_json::to_value(set_params(&args)).unwrap())
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn set_needs_a_setting_and_each_option_reaches_its_own_field() {
        let every = "set --output Main --rate 48000 --buffer 256 --master 1/2 --cue 3/4 \
                     --cue-device Phones --booth 5/6 --booth-device Booth --booth-gain-db -6 \
                     --deck-a-in-device InA --deck-a-in 1/2 --deck-b-in-device InB \
                     --deck-b-in 3/4 --mic-in-device Mic --mic-in 7/8 --force";
        assert_eq!(
            set(every).unwrap(),
            json!({
                "output_device": "Main", "sample_rate": 48000, "buffer_frames": 256,
                "master_pair": "1/2", "cue_pair": "3/4", "cue_device": "Phones",
                "booth_pair": "5/6", "booth_device": "Booth", "booth_gain_db": -6.0,
                "deck_a_input_device": "InA", "deck_a_input_pair": "1/2",
                "deck_b_input_device": "InB", "deck_b_input_pair": "3/4",
                "mic_input_device": "Mic", "mic_input_pair": "7/8", "force": true,
            })
        );
        // Options that were not given are not sent.
        assert_eq!(set("set --cue off").unwrap(), json!({"cue_pair": "off"}));
        assert_eq!(
            set("set --rate 44100").unwrap(),
            json!({"sample_rate": 44100})
        );
        for bad in ["set", "set --force", "set --rate 0"] {
            assert!(set(bad).is_err(), "{bad}");
        }
    }
}
