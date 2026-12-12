//! Speech composes independently replaceable roles behind the existing session
//! contract. Hosts register compiled factories; models never supply executable code.
use super::engine::{
    EngineError, EngineFactory, EngineInfo, StreamingStt, SttOptions, Tts, TurnDetector, Vad,
};
use super::protocol::EngineKind;
use std::sync::Arc;

pub struct Speech {
    recognition: Arc<dyn EngineFactory>,
    synthesis: Arc<dyn EngineFactory>,
    activity: Arc<dyn EngineFactory>,
    turns: Arc<dyn EngineFactory>,
}

impl Speech {
    /// Start with an existing engine. Replace only the roles that need to change.
    pub fn new(engine: Arc<dyn EngineFactory>) -> Self {
        Self {
            recognition: engine.clone(),
            synthesis: engine.clone(),
            activity: engine.clone(),
            turns: engine,
        }
    }
    pub fn with_recognition(mut self, engine: Arc<dyn EngineFactory>) -> Self {
        self.recognition = engine;
        self
    }
    pub fn with_synthesis(mut self, engine: Arc<dyn EngineFactory>) -> Self {
        self.synthesis = engine;
        self
    }
    pub fn with_activity(mut self, engine: Arc<dyn EngineFactory>) -> Self {
        self.activity = engine;
        self
    }
    pub fn with_turns(mut self, engine: Arc<dyn EngineFactory>) -> Self {
        self.turns = engine;
        self
    }
}

impl EngineFactory for Speech {
    fn info(&self, stt: &SttOptions) -> EngineInfo {
        let recognition = self.recognition.info(stt);
        let synthesis = self.synthesis.info(stt);
        let activity = self.activity.info(stt);
        let turns = self.turns.info(stt);
        // Do not describe a mixed local/managed pipeline as wholly on-device.
        let kind = if [recognition.kind, synthesis.kind, activity.kind, turns.kind]
            .contains(&EngineKind::Cloud)
        {
            EngineKind::Cloud
        } else {
            EngineKind::Device
        };
        EngineInfo {
            kind,
            stt_model: recognition.stt_model,
            tts_model: synthesis.tts_model,
            vad_model: activity.vad_model,
            turn_model: turns.turn_model,
            voices: synthesis.voices,
            default_voice: synthesis.default_voice,
        }
    }
    fn stt(&self, options: &SttOptions) -> Result<Box<dyn StreamingStt>, EngineError> {
        self.recognition.stt(options)
    }
    fn tts(&self) -> Result<Box<dyn Tts>, EngineError> {
        self.synthesis.tts()
    }
    fn tts_for(&self, owner: Option<&str>) -> Result<Box<dyn Tts>, EngineError> {
        self.synthesis.tts_for(owner)
    }
    fn check_voice(&self, owner: Option<&str>, voice: &str) -> Result<(), EngineError> {
        self.synthesis.check_voice(owner, voice)
    }
    fn prepare_phrases(&self, texts: &[String], voice: &str) {
        self.synthesis.prepare_phrases(texts, voice);
    }
    fn vad(&self) -> Result<Box<dyn Vad>, EngineError> {
        self.activity.vad()
    }
    fn turn_detector(&self) -> Result<Option<Box<dyn TurnDetector>>, EngineError> {
        self.turns.turn_detector()
    }
}
