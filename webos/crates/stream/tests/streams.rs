//! Reads short real streams, made with ffmpeg, of each kind channels use. What's expected is what
//! ffprobe says of them.

use stream::audio::{self, Sound};
use stream::ts::{Codec, Demuxer, Item, Packet, Track};
use stream::video::{self, Colour, Picture};

fn read(name: &str, piece: usize) -> (Vec<Track>, Vec<Packet>, usize) {
    let data = std::fs::read(format!("{}/tests/data/{name}.ts", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let mut demuxer = Demuxer::default();
    let (mut tracks, mut packets) = (Vec::new(), Vec::new());
    for piece in data.chunks(piece) {
        for item in demuxer.feed(piece) {
            match item {
                Item::Tracks(t) => tracks = t,
                Item::Packet(p) => packets.push(p),
            }
        }
    }
    (tracks, packets, demuxer.lost)
}

struct Found {
    codecs: [Codec; 2],
    picture: Picture,
    sound: Option<Sound>,
    frames: usize,
    mastering: Option<video::Mastering>,
}

fn look(name: &str) -> Found {
    let (tracks, packets, lost) = read(name, 1000);
    // However it arrives, it reads the same.
    assert_eq!(read(name, 188 * 7), (tracks.clone(), read(name, 188 * 7).1, lost));
    assert_eq!(read(name, 1).1, packets);
    assert_eq!(lost, 0);
    let of = |track: &Track| packets.iter().filter(|p| p.pid == track.pid).collect::<Vec<_>>();
    let (pictures, sounds) = (of(&tracks[0]), of(&tracks[1]));
    assert!(pictures.iter().chain(&sounds).all(|p| p.pts.is_some()));
    Found {
        codecs: [tracks[0].codec, tracks[1].codec],
        picture: video::start(tracks[0].codec, &pictures[0].data).expect("the first picture is complete"),
        sound: audio::describe(tracks[1].codec, &sounds[0].data),
        frames: pictures.len(),
        mastering: video::mastering(&pictures[0].data),
    }
}

#[test]
fn interlaced_hd() {
    let found = look("h264-1080i-mp2");
    assert_eq!(found.codecs, [Codec::H264, Codec::MpegAudio]);
    assert_eq!((found.picture.width, found.picture.height), (1920, 1080));
    assert_eq!(found.sound, Some(Sound { channels: 2, rate: 48_000 }));
    assert!(found.picture.interlaced);
    assert_eq!(found.picture.rate, Some((50, 2)));
    assert_eq!(found.picture.colour, Some(Colour { primaries: 1, transfer: 1, matrix: 1, full_range: false }));
}

#[test]
fn hdr_4k() {
    let found = look("hevc-2160p-hdr10-eac3");
    assert_eq!(found.codecs, [Codec::Hevc, Codec::Eac3]);
    assert_eq!((found.picture.width, found.picture.height), (3840, 2160));
    assert!(!found.picture.interlaced);
    assert_eq!(found.picture.rate, Some((50, 1)));
    assert_eq!(found.picture.colour, Some(Colour { primaries: 9, transfer: 16, matrix: 9, full_range: false }));
    assert_eq!(found.sound, Some(Sound { channels: 6, rate: 48_000 }));
    let mastering = found.mastering.unwrap();
    assert_eq!(mastering.primaries, [(8500, 39850), (6550, 2300), (35400, 14600)]);
    assert_eq!((mastering.white, mastering.brightest, mastering.darkest), ((15635, 16450), 10_000_000, 47));
    assert_eq!((mastering.brightest_content, mastering.brightest_average), (1000, 400));
}

#[test]
fn interlaced_sd() {
    let found = look("mpeg2-576i-ac3");
    assert_eq!(found.codecs, [Codec::Mpeg2, Codec::Ac3]);
    assert_eq!((found.picture.width, found.picture.height), (720, 576));
    assert!(found.picture.interlaced);
    assert_eq!(found.picture.rate, Some((25, 1)));
    assert_eq!(found.sound, Some(Sound { channels: 2, rate: 48_000 }));
}

#[test]
fn a_picture_labelled_as_something_else() {
    let (tracks, packets, _) = read("mpeg2-as-h264", 1000);
    assert_eq!(tracks[0].codec, Codec::H264);
    let (_, right, _) = read("mpeg2-576i-ac3", 1000);
    for (packet, right) in packets.iter().zip(&right).filter(|(p, _)| p.pid == tracks[0].pid) {
        assert_eq!(video::really(Codec::H264, &packet.data), Codec::Mpeg2);
        assert_eq!(video::start(Codec::H264, &packet.data), video::start(Codec::Mpeg2, &right.data));
    }
    // What's labelled as it should be stays that way.
    for name in ["h264-720p-aac", "h264-1080i-mp2", "hevc-2160p-hdr10-eac3"] {
        let (tracks, packets, _) = read(name, 1000);
        let mut pictures = packets.iter().filter(|p| p.pid == tracks[0].pid);
        assert!(pictures.all(|p| video::really(tracks[0].codec, &p.data) == tracks[0].codec), "{name}");
    }
}

#[test]
fn hd() {
    let found = look("h264-720p-aac");
    assert_eq!(found.codecs, [Codec::H264, Codec::Aac]);
    assert_eq!((found.picture.width, found.picture.height), (1280, 720));
    assert!(!found.picture.interlaced);
    assert_eq!(found.sound, Some(Sound { channels: 2, rate: 44_100 }));
    assert_eq!(found.mastering, None);
    assert!(found.frames >= 19, "the last picture isn't known to be complete: {}", found.frames);
}

#[test]
fn a_damaged_stream_loses_only_what_was_damaged() {
    let data = std::fs::read(format!("{}/tests/data/h264-720p-aac.ts", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let count = |data: &[u8]| {
        let mut demuxer = Demuxer::default();
        let packets = demuxer.feed(data).into_iter().filter(|i| matches!(i, Item::Packet(_))).count();
        (packets, demuxer.lost)
    };
    let (whole, _) = count(&data);
    let middle = data.len() / 188 / 2 * 188;
    let (hurt, lost) = count(&[&data[..middle], &data[middle + 100..]].concat());
    assert!(lost >= 1 && hurt < whole && hurt + 3 >= whole, "{hurt} of {whole}, {lost} lost");
}
