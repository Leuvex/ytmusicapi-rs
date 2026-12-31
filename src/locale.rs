//! Supported regions and localized YouTube Music labels.

// Rust port by Max (Leuvex)
// SPDX-License-Identifier: MIT
// The `Labels` type maps translated search categories, channel sections, and
// credit headings to stable keys across supported languages.

use crate::{AlbumKind, Error, Result};

// Supported WEB_REMIX country selectors for context.client.gl.
pub(crate) const REGIONS: &[&str] = &[
    "AE", "AR", "AT", "AU", "AZ", "BA", "BD", "BE", "BG", "BH", "BO", "BR", "BY", "CA", "CH", "CL",
    "CO", "CR", "CY", "CZ", "DE", "DK", "DO", "DZ", "EC", "EE", "EG", "ES", "FI", "FR", "GB", "GE",
    "GH", "GR", "GT", "HK", "HN", "HR", "HU", "ID", "IE", "IL", "IN", "IQ", "IS", "IT", "JM", "JO",
    "JP", "KE", "KH", "KR", "KW", "KZ", "LA", "LB", "LI", "LK", "LT", "LU", "LV", "LY", "MA", "ME",
    "MK", "MT", "MX", "MY", "NG", "NI", "NL", "NO", "NP", "NZ", "OM", "PA", "PE", "PG", "PH", "PK",
    "PL", "PR", "PT", "PY", "QA", "RO", "RS", "RU", "SA", "SE", "SG", "SI", "SK", "SN", "SV", "TH",
    "TN", "TR", "TW", "TZ", "UA", "UG", "US", "UY", "VE", "VN", "YE", "ZA", "ZW",
];
const KINDS: [&str; 9] = [
    "album", "artist", "playlist", "song", "video", "station", "profile", "podcast", "episode",
];
const CHANNELS: [&str; 8] = [
    "albums",
    "singles",
    "shows",
    "videos",
    "playlists",
    "related",
    "episodes",
    "podcasts",
];

pub(crate) struct Labels {
    kinds: [&'static str; 9],
    channels: [&'static str; 8],
    credits: [&'static str; 4],
}

fn normalized(title: &str) -> String {
    title
        .trim()
        .to_lowercase()
        .replace(['\u{a0}', '\u{202f}'], " ")
}

impl Labels {
    pub fn credit(&self, title: &str) -> Option<&'static str> {
        const KEYS: [&str; 4] = [
            "performed_by",
            "written_by",
            "produced_by",
            "music_metadata_provided_by",
        ];
        let title = normalized(title);
        self.credits
            .iter()
            .position(|s| normalized(s) == title)
            .map(|i| KEYS[i])
    }

    fn alias(word: &str, title: &str) -> bool {
        matches!(
            (word, title),
            ("песня", "песни" | "трек" | "треки")
                | ("художник", "исполнитель" | "исполнители")
                | ("профиль", "профили")
        )
    }

    pub fn matches(&self, kind: &str, title: &str, single_shelf: bool) -> bool {
        let lower = normalized(title);
        let Some(i) = KINDS.iter().position(|&k| k == kind) else {
            return false;
        };
        let matches = |word: &str| {
            Self::alias(word, &lower)
                || if word.chars().count() == 1 {
                    lower
                        .split(|c: char| !c.is_alphanumeric())
                        .any(|part| part == word)
                } else {
                    lower.contains(word)
                }
        };
        // A server-filtered shelf may use an unfamiliar plural or a completely different word.
        matches(self.kinds[i])
            || (single_shelf
                && !self
                    .kinds
                    .iter()
                    .any(|word| lower.contains(word) || Self::alias(word, &lower)))
    }

    pub fn kind(&self, title: &str) -> Option<&'static str> {
        let text = normalized(title);
        self.kinds
            .iter()
            .position(|s| *s == text || Self::alias(s, &text))
            .map(|i| KINDS[i])
    }

    pub fn channel(&self, title: &str) -> Option<&'static str> {
        let text = normalized(title);
        self.channels
            .iter()
            .position(|&s| {
                s == text
                    || match s {
                        "팬들이 좋아할 만한 아티스트" => matches!(
                            text.as_str(),
                            "팬들이 좋아할 만한 음악" | "fans might also like"
                        ),
                        "ролики" => text == "видео",
                        "связанные с" => text == "похожие исполнители",
                        "плейлисты" => {
                            text == "плейлисты исполнителя"
                                || text.starts_with("плейлисты исполнителя ")
                        }
                        _ => false,
                    }
            })
            .map(|i| CHANNELS[i])
    }

    // ytmusicapi 1.12.5 gettext catalogs, in the order of KINDS and CHANNELS above.
    #[rustfmt::skip]
    // Localized card, credit and shelf labels from WEB_REMIX responses.
    const ALL: &'static [(&'static str, Labels)] = &[
        ("ar", Labels {
            credits: ["أداء","تأليف","إنتاج","الجهة التي قدّمت البيانات الوصفية للمحتوى الموسيقي"],
            kinds: ["ألبوم","فنان","قائمة التشغيل","أغنية","فيديو","محطة","الملف الشخصي","بودكاست","حلقة"],
            channels: ["ألبومات","أغانٍ منفردة وحلقات","الكتب المسموعة والعروض","أشرطة فيديو","قوائم التشغيل","ذات صلة","أحدث الحلقات","بودكاست"],
        }),
        ("cs", Labels {
            credits: ["Nahráno:","Autor:","Produkce:","Hudební metadata poskytuje:"],
            kinds: ["album","interpret","playlist","skladba","video","stanice","profil","podcast","epizoda"],
            channels: ["alba","singly a ep","pořady","videa","playlisty","související","epizody","podcasty"],
        }),
        ("de", Labels {
            credits: ["Interpretiert von","Geschrieben von","Produziert von","Musik-Metadaten von"],
            kinds: ["album","künstler","playlist","titel","video","sender","profil","podcast","folge"],
            channels: ["alben","singles & eps","hörbücher und serien","videos","playlists","das könnte fans auch gefallen","neueste folgen","podcasts"],
        }),
        ("en", Labels {
            credits: ["Performed by","Written by","Produced by","Music metadata provided by"],
            kinds: KINDS,
            channels: ["albums","singles & eps","audiobooks and shows","videos","playlists","fans might also like","latest episodes","podcasts"],
        }),
        ("es", Labels {
            credits: ["Interpretada por","Escrita por","Producida por","Metadatos de música proporcionados por"],
            kinds: ["álbum","artista","lista de reproducción","canción","vídeo","emisora","perfil","pódcast","episodio"],
            channels: ["álbumes","singles y eps","audiolibros y series","vídeos","listas de reproducción","puede que también te guste","últimos episodios","pódcasts"],
        }),
        ("fr", Labels {
            credits: ["Interprète(s)","Auteur(s)/Compositeur(s)","Producteur(s)","Métadonnées du titre"],
            kinds: ["album","artiste","playlist","titre","vidéo","radio","profil","podcast","épisode"],
            channels: ["albums","singles et ep","livres audio et émissions","vidéos","playlists","vous aimerez peut-être aussi","épisodes les plus récents","podcasts"],
        }),
        ("hi", Labels {
            credits: ["परफ़ॉर्म करने वाले कलाकार","लेखक","प्रोड्यूसर","संगीत का मेटाडेटा देने वाला लेबल"],
            kinds: ["एल्‍बम","कलाकार","प्लेलिस्ट","गीत","वीडियो","स्टेशन","प्रोफ़ाइल","पॉडकास्ट","एपिसोड"],
            channels: ["एलबम","गाने और ईपी","ऑडियो बुक और ऑडियो शो","वीडियो","प्लेलिस्ट","सम्बंधित","सबसे नए एपिसोड","पॉडकास्ट"],
        }),
        ("it", Labels {
            credits: ["Eseguito da","Scritto da","Prodotto da","Metadati dei contenuti musicali forniti da"],
            kinds: ["album","artista","playlist","brano","video","stazione","profilo","podcast","puntata"],
            channels: ["album","singoli ed ep","audiolibri e programmi","video","playlist","ai fan potrebbe anche piacere","puntate più recenti","podcast"],
        }),
        ("ja", Labels {
            credits: ["演奏","作詞・作曲","プロデューサー","音楽のメタデータの提供者"],
            kinds: ["アルバム","アーティスト","プレイリスト","曲","動画","ステーション","プロフィール","ポッドキャスト","エピソード"],
            channels: ["アルバム","シングルと ep","オーディオブックと番組","動画","プレイリスト","おすすめのアーティスト","最新エピソード","ポッドキャスト"],
        }),
        ("ko", Labels {
            credits: ["연주","작곡","프로듀싱","음악 메타데이터 제공"],
            kinds: ["앨범","아티스트","재생목록","노래","동영상","스테이션","프로필","팟캐스트","에피소드"],
            channels: ["앨범","싱글 및 ep","오디오북 및 프로그램","동영상","재생목록","팬들이 좋아할 만한 아티스트","최신 에피소드","팟캐스트"],
        }),
        ("nl", Labels {
            credits: ["Uitgevoerd door","Geschreven door","Geproduceerd door","Muzikale metadata van"],
            kinds: ["album","artiest","afspeellijst","nummer","video","station","profiel","podcast","aflevering"],
            channels: ["albums","singles en ep's","audioboeken en -series","video's","afspeellijsten","gerelateerd","nieuwste afleveringen","podcasts"],
        }),
        ("pt", Labels {
            credits: ["Interpretação de","Composição de","Produzido por","Metadados de música fornecidos por"],
            kinds: ["álbum","artista","lista de reprodução","música","vídeo","estação","perfil","podcast","episódio"],
            channels: ["álbuns","singles e eps","audiolivros e programas","vídeos","listas de reprodução","relacionado","episódios novos","podcasts"],
        }),
        ("ru", Labels {
            credits: ["Исполнитель","Автор сценария","Продюсер","Автор метаданных трека"],
            kinds: ["альбом","художник","плейлист","песня","видео","станция","профиль","подкаст","выпуск"],
            channels: ["альбомы","синглы и выпуски","аудиокниги и аудиошоу","ролики","плейлисты","связанные с","новые выпуски","подкасты"],
        }),
        ("tr", Labels {
            credits: ["Seslendiren","Yazar","Yapımcı","Müzik meta verisini sağlayan"],
            kinds: ["albüm","sanatçı","çalma listesi","şarkı","video","istasyon","profil","podcast","bölüm"],
            channels: ["albümler","single'lar ve ep'ler","sesli kitaplar ve programlar","videolar","çalma listeleri","ilişkili","son bölümler","podcast'ler"],
        }),
        ("ur", Labels {
            credits: ["پرفارمنس منجانب","مصنفین","پروڈیوسرز","میوزک میٹا ڈیٹا فراہم کردہ بذریعہ"],
            kinds: ["البم","فنکار","پلے لسٹ","نغمہ","ویڈیو","اسٹیشن","پروفائل","پوڈکاسٹ","ایپی سوڈ"],
            channels: ["البمز","سنگلز اور eps","آڈیو بکس اور شوز","ویڈیوز","پلے لسٹس","متعلقہ","تازہ ترین ایپی سوڈز","پوڈکاسٹس"],
        }),
        ("zh_CN", Labels {
            credits: ["表演者","词曲作者","制作人","音乐元数据提供者"],
            kinds: ["专辑","音乐人","播放列表","歌曲","视频","电台","个人资料","播客","分集"],
            channels: ["专辑","单曲和迷你专辑","有声读物和节目","视频","精选","粉丝可能还会喜欢","最新分集","播客"],
        }),
        ("zh_TW", Labels {
            credits: ["演出者","作曲者","製作人","音樂中繼資料提供者"],
            kinds: ["專輯","藝人","播放清單","歌曲","影片","電台","個人資料","podcast","單集"],
            channels: ["專輯","單曲與迷你專輯","有聲書與節目","影片","精選收錄","粉絲可能也會喜歡","最新集數","podcast"],
        }),
    ];
}

pub(crate) fn labels(language: &str) -> Result<&'static Labels> {
    Labels::ALL
        .iter()
        .find_map(|(code, labels)| (*code == language).then_some(labels))
        .ok_or(Error::Invalid("language"))
}

// Short spoken-audio cards may only have a localized seconds label in the subtitle.
pub(crate) fn seconds_label(value: &str) -> Option<u64> {
    let value = value.trim();
    let end = value.find(|c: char| !c.is_ascii_digit())?;
    let unit = value[end..].trim().trim_end_matches('.');
    match unit.to_lowercase().as_str() {
        "s" | "sec" | "secs" | "seg" | "sek" | "sn" | "с" | "сек" | "ث" | "ثانية" | "ثوان"
        | "ثوانٍ" | "सेकंड" | "सेकेंड" | "سیکنڈ" | "秒" | "초" => {
            value[..end].parse().ok()
        }
        _ => None,
    }
}

pub(crate) fn album_kind(label: &str) -> AlbumKind {
    match label.trim().to_lowercase().as_str() {
        "single"
        | "сингл"
        | "أغنية منفردة"
        | "singl"
        | "सिंगल"
        | "singolo"
        | "シングル"
        | "싱글"
        | "واحد"
        | "单曲"
        | "單曲" => AlbumKind::Single,
        "ep" | "мини-альбом" | "ألبوم قصير" | "ईपी" | "迷你专辑" => {
            AlbumKind::Ep
        }
        "compilation" | "сборник" => AlbumKind::Compilation,
        name if Labels::ALL
            .iter()
            .any(|(_, labels)| labels.kinds[0] == name) =>
        {
            AlbumKind::Album
        }
        _ => AlbumKind::Unknown(label.to_owned()),
    }
}
