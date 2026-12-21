//! Version-tolerant wire form of [`Operation`].
//!
//! Operation frames travel as bincode between the terminal service, the app
//! and remote runtimes, which may come from different builds. Bincode cannot
//! skip unknown fields, so the original variant layout is frozen: a CSI
//! without subparameters is encoded exactly as before, and only a CSI that
//! actually carries `:` subparameters uses `CsiSub`, appended after every
//! original variant. Older peers therefore decode everything except colon
//! CSIs, and frames from older peers decode here unchanged.
//!
//! New variants may only be appended at the end; never reorder or change an
//! existing one.
use crate::operations::Operation;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize)]
enum WireRef<'a> {
    Text(&'a str),
    Control(u8),
    Csi {
        params: &'a [u16],
        private: Option<u8>,
        intermediates: &'a [u8],
        action: u8,
    },
    Esc {
        intermediates: &'a [u8],
        byte: u8,
    },
    Osc(&'a [u8]),
    Apc(&'a [u8]),
    Dcs(&'a [u8]),
    CsiSub {
        params: &'a [u16],
        colon_before: &'a [bool],
        private: Option<u8>,
        intermediates: &'a [u8],
        action: u8,
    },
}

#[derive(Deserialize)]
enum Wire {
    Text(String),
    Control(u8),
    Csi {
        params: Vec<u16>,
        private: Option<u8>,
        intermediates: Vec<u8>,
        action: u8,
    },
    Esc {
        intermediates: Vec<u8>,
        byte: u8,
    },
    Osc(Vec<u8>),
    Apc(Vec<u8>),
    Dcs(Vec<u8>),
    CsiSub {
        params: Vec<u16>,
        colon_before: Vec<bool>,
        private: Option<u8>,
        intermediates: Vec<u8>,
        action: u8,
    },
}

impl Serialize for Operation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match self {
            Operation::Text(text) => WireRef::Text(text),
            Operation::Control(byte) => WireRef::Control(*byte),
            Operation::Csi {
                params,
                colon_before,
                private,
                intermediates,
                action,
            } => {
                if colon_before.iter().any(|colon| *colon) {
                    WireRef::CsiSub {
                        params,
                        colon_before,
                        private: *private,
                        intermediates,
                        action: *action,
                    }
                } else {
                    WireRef::Csi {
                        params,
                        private: *private,
                        intermediates,
                        action: *action,
                    }
                }
            }
            Operation::Esc {
                intermediates,
                byte,
            } => WireRef::Esc {
                intermediates,
                byte: *byte,
            },
            Operation::Osc(bytes) => WireRef::Osc(bytes),
            Operation::Apc(bytes) => WireRef::Apc(bytes),
            Operation::Dcs(bytes) => WireRef::Dcs(bytes),
        };
        wire.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Operation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Wire::deserialize(deserializer)? {
            Wire::Text(text) => Operation::Text(text),
            Wire::Control(byte) => Operation::Control(byte),
            Wire::Csi {
                params,
                private,
                intermediates,
                action,
            } => Operation::Csi {
                params,
                colon_before: Vec::new(),
                private,
                intermediates,
                action,
            },
            Wire::CsiSub {
                params,
                colon_before,
                private,
                intermediates,
                action,
            } => Operation::Csi {
                params,
                colon_before,
                private,
                intermediates,
                action,
            },
            Wire::Esc {
                intermediates,
                byte,
            } => Operation::Esc {
                intermediates,
                byte,
            },
            Wire::Osc(bytes) => Operation::Osc(bytes),
            Wire::Apc(bytes) => Operation::Apc(bytes),
            Wire::Dcs(bytes) => Operation::Dcs(bytes),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bincode::Options;

    /// The operation layout every earlier build speaks. Frozen: do not edit.
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    enum Legacy {
        Text(String),
        Control(u8),
        Csi {
            params: Vec<u16>,
            private: Option<u8>,
            intermediates: Vec<u8>,
            action: u8,
        },
        Esc {
            intermediates: Vec<u8>,
            byte: u8,
        },
        Osc(Vec<u8>),
        Apc(Vec<u8>),
        Dcs(Vec<u8>),
    }

    fn codec() -> impl Options {
        bincode::DefaultOptions::new().with_varint_encoding()
    }

    #[test]
    fn legacy_frames_decode() {
        let legacy = vec![
            Legacy::Text("hi".into()),
            Legacy::Csi {
                params: vec![1, 31],
                private: None,
                intermediates: vec![],
                action: b'm',
            },
            Legacy::Osc(b"7;file:///".to_vec()),
        ];
        let bytes = codec().serialize(&legacy).unwrap();
        let ops: Vec<Operation> = codec().deserialize(&bytes).unwrap();
        assert_eq!(
            ops[1],
            Operation::Csi {
                params: vec![1, 31],
                colon_before: vec![],
                private: None,
                intermediates: vec![],
                action: b'm',
            }
        );
        assert_eq!(ops[2], Operation::Osc(b"7;file:///".to_vec()));
    }

    #[test]
    fn plain_csi_stays_readable_by_older_builds() {
        let ops = vec![
            Operation::Csi {
                params: vec![2, 5],
                colon_before: vec![false, false],
                private: Some(b'?'),
                intermediates: vec![],
                action: b'h',
            },
            Operation::Dcs(b"q".to_vec()),
        ];
        let bytes = codec().serialize(&ops).unwrap();
        let legacy: Vec<Legacy> = codec().deserialize(&bytes).unwrap();
        assert_eq!(legacy[1], Legacy::Dcs(b"q".to_vec()));
    }

    #[test]
    fn colon_csi_round_trips() {
        let ops = vec![Operation::Csi {
            params: vec![4, 3],
            colon_before: vec![false, true],
            private: None,
            intermediates: vec![],
            action: b'm',
        }];
        let bytes = codec().serialize(&ops).unwrap();
        let back: Vec<Operation> = codec().deserialize(&bytes).unwrap();
        assert_eq!(back, ops);
        let json = serde_json::to_string(&ops).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Operation>>(&json).unwrap(), ops);
    }
}
