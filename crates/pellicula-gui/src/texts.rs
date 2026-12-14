//! Everything the app says, in English and Vietnamese.

use pellicula::locale::Lang;

use crate::form::Missing;

pub(crate) struct Texts {
    pub(crate) tagline: &'static str,
    pub(crate) tab_encode: &'static str,
    pub(crate) tab_decode: &'static str,
    pub(crate) tab_check: &'static str,
    pub(crate) tab_download: &'static str,
    pub(crate) drop_input: &'static str,
    pub(crate) drop_videos: &'static str,
    pub(crate) pick_file: &'static str,
    pub(crate) pick_folder: &'static str,
    pub(crate) pick_videos: &'static str,
    pub(crate) choose: &'static str,
    pub(crate) speed: &'static str,
    pub(crate) fast: &'static str,
    pub(crate) fast_note: &'static str,
    pub(crate) balanced: &'static str,
    pub(crate) balanced_note: &'static str,
    pub(crate) safe: &'static str,
    pub(crate) safe_note: &'static str,
    pub(crate) save_video_as: &'static str,
    pub(crate) split: &'static str,
    pub(crate) minutes: &'static str,
    pub(crate) split_note: &'static str,
    pub(crate) lock_with: &'static str,
    pub(crate) password: &'static str,
    pub(crate) password_again: &'static str,
    pub(crate) key_file: &'static str,
    pub(crate) public_key_file: &'static str,
    pub(crate) private_key_file: &'static str,
    pub(crate) password_note: &'static str,
    pub(crate) key_note: &'static str,
    pub(crate) start_encode: &'static str,
    pub(crate) put_files_in: &'static str,
    pub(crate) start_decode: &'static str,
    pub(crate) start_list: &'static str,
    pub(crate) check_note: &'static str,
    pub(crate) start_check: &'static str,
    pub(crate) address: &'static str,
    pub(crate) save_as: &'static str,
    pub(crate) download_note: &'static str,
    pub(crate) start_download: &'static str,
    pub(crate) working: &'static str,
    pub(crate) cancel: &'static str,
    pub(crate) left: &'static str,
    pub(crate) frames: &'static str,
    pub(crate) stopped: &'static str,
    pub(crate) failed: &'static str,
    pub(crate) done: &'static str,
    pub(crate) next_upload: &'static str,
    pub(crate) worn: &'static str,
    pub(crate) downloading: &'static str,
    pub(crate) files: &'static str,
    pub(crate) no_sandbox: &'static str,
}

pub(crate) const EN: Texts = Texts {
    tagline: "Store files in a video that survives re-encoding, and get them back.",
    tab_encode: "Make a video",
    tab_decode: "Get files back",
    tab_check: "Check a video",
    tab_download: "Download",
    drop_input: "Drop a file or folder here",
    drop_videos: "Drop the video here (for a video in parts, drop all parts)",
    pick_file: "Choose a file…",
    pick_folder: "Choose a folder…",
    pick_videos: "Choose videos…",
    choose: "Choose…",
    speed: "Speed",
    fast: "Fast",
    fast_note: "about 350 kB/s; needs about 11 Mbit/s at 1080p",
    balanced: "Balanced",
    balanced_note: "about 88 kB/s",
    safe: "Safe",
    safe_note: "about 29 kB/s; for sites that compress hard",
    save_video_as: "Save the video as",
    split: "Split into parts every",
    minutes: "minutes",
    split_note: "YouTube allows up to 12 hours per video.",
    lock_with: "Lock with",
    password: "Password",
    password_again: "Password again",
    key_file: "Key file",
    public_key_file: "Public key file (.pub)",
    private_key_file: "Key file",
    password_note: "Without the password the files cannot be recovered. Nobody can reset it.",
    key_note: "Keys made by pellicula keygen also protect against future quantum computers. Keys from older versions still work.",
    start_encode: "Make the video",
    put_files_in: "Put the files in a new folder",
    start_decode: "Get the files",
    start_list: "Show what it holds",
    check_note: "Checks that every file can still be recovered. No password needed.",
    start_check: "Check",
    address: "Video address",
    save_as: "Save as",
    download_note: "Downloads the best 1080p copy with yt-dlp, then checks it.",
    start_download: "Download and check",
    working: "Working…",
    cancel: "Cancel",
    left: "left",
    frames: "frames",
    stopped: "Stopped. Nothing was left behind.",
    failed: "Did not work",
    done: "Done",
    next_upload: "Next: upload it, then download it back on the Download tab to check it before deleting anything.",
    worn: "More than half of the protection is used up. It still decodes, but keep another copy.",
    downloading: "Downloading…",
    files: "files",
    no_sandbox: "Windows cannot confine FFmpeg; open only videos you trust, or use Linux or macOS.",
};

pub(crate) const VI: Texts = Texts {
    tagline: "Cất file vào video chịu được việc nén lại, rồi lấy lại.",
    tab_encode: "Tạo video",
    tab_decode: "Lấy file lại",
    tab_check: "Kiểm tra",
    tab_download: "Tải về",
    drop_input: "Kéo file hoặc thư mục vào đây",
    drop_videos: "Kéo video vào đây (video nhiều phần thì kéo tất cả các phần)",
    pick_file: "Chọn file…",
    pick_folder: "Chọn thư mục…",
    pick_videos: "Chọn video…",
    choose: "Chọn…",
    speed: "Tốc độ",
    fast: "Nhanh",
    fast_note: "khoảng 350 kB/s; cần khoảng 11 Mbit/s ở 1080p",
    balanced: "Vừa",
    balanced_note: "khoảng 88 kB/s",
    safe: "An toàn",
    safe_note: "khoảng 29 kB/s; cho trang nén mạnh",
    save_video_as: "Lưu video thành",
    split: "Chia thành nhiều phần, mỗi phần",
    minutes: "phút",
    split_note: "YouTube cho mỗi video dài tối đa 12 giờ.",
    lock_with: "Khóa bằng",
    password: "Mật khẩu",
    password_again: "Nhập lại mật khẩu",
    key_file: "Tệp khóa",
    public_key_file: "Tệp khóa công khai (.pub)",
    private_key_file: "Tệp khóa",
    password_note: "Mất mật khẩu là mất dữ liệu. Không ai lấy lại được.",
    key_note: "Khóa tạo bằng pellicula keygen còn chống được máy tính lượng tử sau này. Khóa của bản cũ vẫn dùng được.",
    start_encode: "Tạo video",
    put_files_in: "Đặt file vào thư mục mới",
    start_decode: "Lấy file",
    start_list: "Xem bên trong",
    check_note: "Kiểm tra mọi file còn lấy lại được không. Không cần mật khẩu.",
    start_check: "Kiểm tra",
    address: "Địa chỉ video",
    save_as: "Lưu thành",
    download_note: "Tải bản 1080p tốt nhất bằng yt-dlp, rồi kiểm tra.",
    start_download: "Tải về và kiểm tra",
    working: "Đang làm…",
    cancel: "Hủy",
    left: "còn lại",
    frames: "khung",
    stopped: "Đã dừng. Không để lại file dở nào.",
    failed: "Không thành công",
    done: "Xong",
    next_upload: "Tiếp theo: tải lên, rồi tải về ở thẻ Tải về để kiểm tra trước khi xóa bất cứ thứ gì.",
    worn: "Đã dùng hơn nửa phần bảo vệ. Vẫn giải mã được, nhưng hãy giữ một bản khác.",
    downloading: "Đang tải về…",
    files: "file",
    no_sandbox: "Windows không nhốt được FFmpeg; chỉ mở video bạn tin, hoặc dùng Linux hay macOS.",
};

pub(crate) fn texts(lang: Lang) -> &'static Texts {
    match lang {
        Lang::En => &EN,
        Lang::Vi => &VI,
    }
}

/// What to do about a form that cannot start yet.
pub(crate) fn missing(lang: Lang, missing: Missing) -> &'static str {
    let vi = lang == Lang::Vi;
    match missing {
        Missing::Input if vi => "Chọn file hoặc thư mục cần cất.",
        Missing::Input => "Choose a file or folder to store.",
        Missing::Videos if vi => "Chọn video.",
        Missing::Videos => "Choose the video.",
        Missing::Output if vi => "Chọn nơi lưu.",
        Missing::Output => "Choose where to save.",
        Missing::OutputExists if vi => "Nơi lưu đã có; chọn tên khác.",
        Missing::OutputExists => "That name is taken; choose another.",
        Missing::Password if vi => "Nhập mật khẩu.",
        Missing::Password => "Type a password.",
        Missing::PasswordsDiffer if vi => "Hai lần nhập mật khẩu khác nhau.",
        Missing::PasswordsDiffer => "The two passwords differ.",
        Missing::KeyFile if vi => "Chọn tệp khóa.",
        Missing::KeyFile => "Choose a key file.",
        Missing::Address if vi => "Dán địa chỉ bắt đầu bằng https://.",
        Missing::Address => "Paste an address starting with https://.",
    }
}

/// The verdict on a checked video.
pub(crate) fn health(lang: Lang, health: &pellicula::ops::Health) -> String {
    let stats = &health.stats;
    let spare = u32::from(stats.group_parity).saturating_sub(stats.worst_group_missing);
    let damaged = stats.bad_frames + stats.unreadable_headers;
    match (damaged + stats.rebuilt_frames, lang) {
        (0, Lang::En) => format!(
            "All {} frames read cleanly; every file can be recovered. Each group can still lose {spare} more frames.",
            stats.video_frames
        ),
        (0, Lang::Vi) => format!(
            "Đọc sạch cả {} khung; mọi file đều lấy lại được. Mỗi nhóm còn chịu được mất thêm {spare} khung.",
            stats.video_frames
        ),
        (_, Lang::En) => format!(
            "Every file can be recovered; {damaged} of {} frames were damaged and repaired. Each group can still lose {spare} more frames.",
            stats.video_frames
        ),
        (_, Lang::Vi) => format!(
            "Mọi file đều lấy lại được; {damaged} trên {} khung bị hỏng và đã được sửa. Mỗi nhóm còn chịu được mất thêm {spare} khung.",
            stats.video_frames
        ),
    }
}

#[cfg(test)]
mod tests {
    use pellicula::ops::{DecodeStats, Health};

    use super::*;

    #[test]
    fn every_reason_and_verdict_has_words_in_both_languages() {
        let all = [
            Missing::Input,
            Missing::Videos,
            Missing::Output,
            Missing::OutputExists,
            Missing::Password,
            Missing::PasswordsDiffer,
            Missing::KeyFile,
            Missing::Address,
        ];
        for reason in all {
            assert_ne!(missing(Lang::En, reason), missing(Lang::Vi, reason));
        }
        let health_of = |bad| Health {
            bytes: 1,
            stats: DecodeStats {
                video_frames: 9,
                bad_frames: bad,
                group_parity: 32,
                worst_group_missing: 2,
                ..DecodeStats::default()
            },
        };
        assert!(health(Lang::En, &health_of(0)).starts_with("All 9 frames"));
        assert!(health(Lang::Vi, &health_of(0)).contains("thêm 30 khung"));
        assert!(health(Lang::En, &health_of(2)).contains("2 of 9 frames"));
        assert!(health(Lang::Vi, &health_of(2)).contains("2 trên 9 khung"));
        assert_eq!(texts(Lang::Vi).cancel, "Hủy");
        assert_eq!(texts(Lang::En).cancel, "Cancel");
    }
}
