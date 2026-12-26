use super::url_properties;

const RAW_H264: [(&str, &str); 2] = [("untimed", "yes"), ("demuxer-lavf-format", "h264")];
const RAW_HEVC: [(&str, &str); 2] = [("untimed", "yes"), ("demuxer-lavf-format", "hevc")];
const DEFAULTS: [(&str, &str); 2] = [("untimed", "no"), ("demuxer-lavf-format", "")];

#[test]
fn raw_annex_b_urls_get_untimed_and_their_format() {
    assert_eq!(url_properties("http://127.0.0.1:5/tok.h264"), RAW_H264);
    assert_eq!(url_properties("http://127.0.0.1:5/tok.hevc"), RAW_HEVC);
    assert_eq!(
        url_properties("http://127.0.0.1:5/TOK.H264?x=1.ts"),
        RAW_H264
    );
    assert_eq!(url_properties("/tmp/clip.hevc#frag"), RAW_HEVC);
}

#[test]
fn every_other_url_resets_to_the_defaults() {
    for url in [
        "http://127.0.0.1:5/tok.ps",
        "http://127.0.0.1:5/tok.ts",
        "http://127.0.0.1:5/tok.ts?name=a.h264",
        "av://lavfi:smptebars=size=640x360:rate=30",
        "mock://AA1111111_1",
        "",
    ] {
        assert_eq!(url_properties(url), DEFAULTS, "{url}");
    }
}
