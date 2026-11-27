use super::*;

#[test]
fn direct_token_contains_exact_write_scopes() {
    let token = pubky::AuthToken::deserialize(&direct_auth_token(&Keypair::random())).unwrap();

    assert_eq!(
        token.capabilities().to_string(),
        "/pub/pubky.app/profile.json:w,/pub/pubky.app/posts/:w,/pub/pubky.app/tags/:w"
    );
    assert_eq!(token.capabilities().len(), 3);
    assert!(!token.capabilities().contains(&pubky::Capability::root()));
    assert!(token
        .capabilities()
        .contains(&pubky::Capability::write(PROFILE_WRITE_SCOPE)));
    assert!(token
        .capabilities()
        .contains(&pubky::Capability::write(POSTS_WRITE_SCOPE)));
    assert!(token
        .capabilities()
        .contains(&pubky::Capability::write(TAGS_WRITE_SCOPE)));
}

#[test]
fn direct_http_client_builds_for_mainnet_and_testnet() {
    assert!(build_direct_http_client(false).is_ok());
    assert!(build_direct_http_client(true).is_ok());
}
