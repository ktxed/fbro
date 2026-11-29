use super::{BroDiscoveryContext, BroProvider};
use crate::bro::model::{
    BroLaunchInputKind, BroOption, BroParam, BroParamChoice, BroPre, BroProtocol, BroSource,
    LaunchRecipe, ResolvedBro,
};
use crate::jobs::hash::HashAlgorithm;

pub struct GenerateHashesProvider;

impl BroProvider for GenerateHashesProvider {
    fn list(&self, ctx: &BroDiscoveryContext<'_>) -> Vec<ResolvedBro> {
        if !ctx.hash_generate_available {
            return Vec::new();
        }
        vec![ResolvedBro {
            option: BroOption {
                id: "builtin:generate-hashes".to_string(),
                name: "Generate hashes".to_string(),
                version: "builtin".to_string(),
                source: BroSource::Native,
                detail: Some(
                    "Create a BLAKE3, SHA or MD5 checksum file for each selected file".to_string(),
                ),
                protocol: BroProtocol::Fnf,
                output: None,
                params: vec![
                    BroParam {
                        id: "algorithm".to_string(),
                        label: "Algorithm".to_string(),
                        kind: BroLaunchInputKind::Choice(algorithm_choices()),
                        required: false,
                        default_value: Some(HashAlgorithm::Blake3.id().to_string()),
                        min_value: None,
                        max_value: None,
                    },
                    BroParam {
                        id: "overwriteExisting".to_string(),
                        label: "Overwrite existing".to_string(),
                        kind: BroLaunchInputKind::Bool,
                        required: false,
                        default_value: Some("false".to_string()),
                        min_value: None,
                        max_value: None,
                    },
                ],
                pre: BroPre {
                    score: 0,
                    reason: String::new(),
                },
            },
            launch: LaunchRecipe::BuiltInGenerateHashes,
        }]
    }
}

/// BLAKE3 first (the default), then the SHA-2 family, then legacy algorithms.
fn algorithm_choices() -> Vec<BroParamChoice> {
    HashAlgorithm::ALL
        .into_iter()
        .map(|algorithm| BroParamChoice {
            value: algorithm.id().to_string(),
            label: algorithm.label().to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_selection_eligibility_and_default_preserve_existing_hashes() {
        let mut ctx = BroDiscoveryContext {
            inputs: &[],
            suggested_output_dir: None,
            source_id: None,
            hash_check_available: false,
            hash_generate_available: false,
        };
        assert!(GenerateHashesProvider.list(&ctx).is_empty());
        ctx.hash_generate_available = true;
        let bros = GenerateHashesProvider.list(&ctx);
        assert_eq!(bros[0].option.id, "builtin:generate-hashes");
        let params = &bros[0].option.params;
        assert_eq!(params[0].id, "algorithm");
        assert_eq!(params[0].default_value.as_deref(), Some("blake3"));
        let BroLaunchInputKind::Choice(choices) = &params[0].kind else {
            panic!("algorithm is a choice");
        };
        assert_eq!(
            choices
                .iter()
                .map(|choice| choice.value.as_str())
                .collect::<Vec<_>>(),
            ["blake3", "sha256", "sha512", "sha384", "sha224", "sha1", "md5"]
        );
        assert_eq!(choices[1].label, "SHA-256");
        assert_eq!(params[1].id, "overwriteExisting");
        assert_eq!(params[1].default_value.as_deref(), Some("false"));
    }
}
