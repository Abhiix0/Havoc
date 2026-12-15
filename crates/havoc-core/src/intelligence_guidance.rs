use serde::Serialize;

use super::Rule;
use crate::{experiment::Selection, runtime::Fault};

#[derive(Debug, Serialize)]
pub struct Guidance {
    pub investigate: &'static str,
    pub why: &'static str,
    pub verify: &'static str,
    pub resolved: &'static str,
}

pub fn for_rule(rule: Rule, selection: Selection) -> Guidance {
    let concern = match rule {
        Rule::SurvivingBoundary => {
            Some("Check assertions immediately below, at, and above the recorded boundary.")
        }
        Rule::SurvivingEquality => {
            Some("Check assertions for equal and unequal operands at this location.")
        }
        Rule::SurvivingComparison => {
            Some("Check assertions for each outcome of the recorded comparison.")
        }
        Rule::SurvivingArithmetic => {
            Some("Check arithmetic edge cases and assertions on their resulting values.")
        }
        Rule::SurvivingBoolean => {
            Some("Check Boolean branches and combinations that distinguish the two operators.")
        }
        Rule::SurvivingCondition => {
            Some("Check observable behaviour when the recorded condition is true and false.")
        }
        Rule::SurvivingReturn => {
            Some("Check assertions about the recorded return value and its callers’ expectations.")
        }
        _ => None,
    };
    if let Some(investigate) = concern {
        return Guidance {
            investigate,
            why: "The recorded tests did not distinguish the source edit.",
            verify: "Review whether the edit changes observable behaviour. If it does, rerun the same selected edit and test discovery configuration with fresh native approval.",
            resolved: "Comparable tests detect the edit, or review establishes that it is equivalent for the intended behaviour.",
        };
    }
    match rule {
        Rule::DetectedMutation => Guidance {
            investigate: "Review the baseline and mutant assertion evidence for this edit.",
            why: "A new observed assertion failure distinguishes the introduced change.",
            verify: "Use the same test configuration and edit with a new approval if repeatability needs checking.",
            resolved: "The recorded evidence already establishes detection for this edit.",
        },
        Rule::RuntimeResilient
        | Rule::RuntimeDegraded
        | Rule::RuntimeFailed
        | Rule::RuntimeRetry
        | Rule::HavocRestoration
        | Rule::ObservedRecovery => Guidance {
            investigate: match (rule, selection) {
                (Rule::HavocRestoration | Rule::ObservedRecovery, _) => {
                    "Compare requests before and after the recorded restoration or availability change."
                }
                (Rule::RuntimeRetry, _) => {
                    "Check which recorded failures preceded retries and whether the retry outcomes met the fixture expectation."
                }
                (
                    _,
                    Selection::RuntimeFault {
                        fault: Fault::Latency,
                        ..
                    },
                ) => "Inspect timeout handling and behaviour after the recorded delayed response.",
                (
                    _,
                    Selection::RuntimeFault {
                        fault: Fault::MalformedBody,
                        ..
                    },
                ) => "Inspect response validation and the fallback for malformed bodies.",
                (
                    _,
                    Selection::RuntimeFault {
                        fault: Fault::InterruptedConnection,
                        ..
                    },
                ) => "Inspect behaviour when the dependency connection closes before a response.",
                _ => {
                    "Inspect dependency failure handling, bounded retry behaviour, and graceful degradation across the recorded requests."
                }
            },
            why: "The confirmed activation and request outcomes locate the behaviour within the recorded schedule.",
            verify: "Rerun the same fixture, fault schedule, and workload with fresh approval. Compare the equivalent baseline and fault timelines.",
            resolved: "A complete equivalent run meets the recorded expectations, with activation and any restoration supported by the timeline.",
        },
        Rule::CleanupPending => Guidance {
            investigate: "Check the owned resource and recovery status in the Safety Lab.",
            why: "Verified cleanup is required independently of any application behaviour.",
            verify: "Use the existing safe recovery controls, then reopen this report.",
            resolved: "The resource registry verifies cleanup for all linked ownership records.",
        },
        _ => Guidance {
            investigate: "Review the reported evidence gap and confirm the baseline and selected workload are executable.",
            why: "The available observations cannot support a stronger experiment conclusion.",
            verify: "Address the recorded stopping condition or missing evidence. Where supported, prepare the same configuration and obtain a fresh approval for a new run.",
            resolved: "A complete authorized run supplies the missing comparable evidence.",
        },
    }
}
