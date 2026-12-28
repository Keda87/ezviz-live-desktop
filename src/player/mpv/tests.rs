use super::{loadfile_args, url_options};

const RAW_H264: Option<&str> = Some(
    "untimed=yes,cache-pause=no,demuxer-lavf-o=use_wallclock_as_timestamps=1,demuxer-lavf-format=h264",
);
const RAW_HEVC: Option<&str> = Some(
    "untimed=yes,cache-pause=no,demuxer-lavf-o=use_wallclock_as_timestamps=1,demuxer-lavf-format=hevc",
);

#[test]
fn raw_annex_b_urls_get_untimed_arrival_times_and_their_format() {
    assert_eq!(url_options("http://127.0.0.1:5/tok.h264"), RAW_H264);
    assert_eq!(url_options("http://127.0.0.1:5/tok.hevc"), RAW_HEVC);
    assert_eq!(url_options("http://127.0.0.1:5/TOK.H264?x=1.ts"), RAW_H264);
    assert_eq!(url_options("/tmp/clip.hevc#frag"), RAW_HEVC);
}

#[test]
fn every_other_url_plays_with_the_defaults() {
    for url in [
        "http://127.0.0.1:5/tok.ps",
        "http://127.0.0.1:5/tok.ts",
        "http://127.0.0.1:5/tok.ts?name=a.h264",
        "av://lavfi:smptebars=size=640x360:rate=30",
        "mock://AA1111111_1",
        "",
    ] {
        assert_eq!(url_options(url), None, "{url}");
    }
}

#[test]
fn loadfile_options_follow_the_index_only_since_client_api_2_3() {
    assert_eq!(
        loadfile_args(2, "u", "a=b"),
        ["loadfile", "u", "replace", "a=b"]
    );
    assert_eq!(
        loadfile_args(3, "u", "a=b"),
        ["loadfile", "u", "replace", "-1", "a=b"]
    );
}
