//! What of the Teams messages the models may see (the user's choice, 2026-12-23): work, and as
//! little as possible of anybody's private life. Decided on this computer by word lists that were
//! tuned on real messages; they are no guarantee, so when in doubt a message stays hidden.
//!
//! - In a one-to-one chat (and a chat whose very name is private) a message needs a sign of work,
//!   in itself or right next to it, and nothing private in or near it. It is shown whole or not at all.
//! - Elsewhere people write their day's plan and why they are late into one message: the private
//!   lines are taken out, with the lines next to them that have no sign of work, and the message
//!   goes when nothing about work is left.
//! - Organizing the company's events (the year-end party) counts as work there.
//! - Passwords, keys, mail addresses and phone numbers are blanked everywhere.
//!
//! Japanese has no spaces between words, so a private word is often a part of another one
//! (ランチ in ブランチ, 生日 in 発生日): NOT_PRIVATE takes those out first.

use std::sync::LazyLock;

use regex::{Captures, Regex};

pub(super) const LEFT_OUT: &str = "[private lines left out]";
const SECRET: &str = "[secret]";
const MINUTE: i64 = 60_000;

/// One message of a chat, in the order they were written.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Draft {
    pub at: i64, // ms since 1970
    pub subject: String,
    pub text: String,
    pub hidden: bool,
}

fn any(words: &[&str]) -> Regex {
    Regex::new(&format!("(?im){}", words.join("|"))).expect("a fixed pattern")
}

/// Work words with a private one inside.
static NOT_PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
    any(&[
        "アップデート|バリデート|ブランチ|ランチャー?|デートコード|政治的|不具合|発生日|再生日|後押し|推し(?:進|量|出|測)",
        "ボーナスポイント|Excel ?辞め|ゲーム(?:機|センター|業界)|家族(?:カード|会員)|親子(?:カード|関係|電文)",
        "[親子](?:プロセス|画面|課題|チケット|会社|要素|機)|(?:端末|機器|電池|バッテリー|本体|基板|異常)の?発熱|発熱(?:試験|量|対策|問題)",
        "定休日|休業日|給与(?:デジタル|システム|明細システム)|病院(?:様|向け|案件|会計|の端末|のPOS)|旅行(?:会社|代理店|業)|医療機関",
        "誕生日(?:項目|フィールド|入力)|結婚式場",
    ])
});

/// Private wherever it is written.
static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
    any(&[
        // health
        "体調|病院|病気|通院|入院|退院|手術|診察|診断書|健康診断|人間ドック|クリニック|歯医者|歯科|眼科|皮膚科|内科|インフル|コロナ(?:に|で|陽性|感染|かか)|陽性",
        "発熱|微熱|高熱|熱が(?:出|あ|下)|3[7-9]度|解熱|頭痛|腹痛|腰痛|生理痛|頭が.{0,8}痛|お腹.{0,5}痛|喉.{0,4}痛|歯が?痛|風邪|咳|嘔吐|吐き気|下痢|めまい|目眩",
        "倦怠感|貧血|服薬|処方|受診|鼻水|熱中症|予防接種|ワクチン|薬(?:待ち|局に(?:行|寄)|をもら)|薬を?飲|体が(?:だる|重)|睡眠不足|眠れ(?:ず|な)|寝込|安静",
        "具合(?:が|も)?悪|横にな(?:ら|り|る|って)|(?:つらい|辛い)状態|疲労|お大事に|ご自愛|療養|本調子|花粉症|妊娠|出産|産休|育休|メンタル|鬱|うつ病|怪我|けが(?:を|し)|骨折",
        "生病|看病|医院|发烧|感冒|咳嗽|头疼|头痛|肚子疼|吃药|身体不舒服|体检|住院|怀孕",
        // family
        "家族|父親|母親|お父さん|お母さん|両親|祖父|祖母|お[じば]いさん|お[じば]あさん|お[じば]さん|おばあちゃん|おじいちゃん|(?:うち|私|僕|俺)の(?:父|母|妻|夫|兄|姉|弟|妹|嫁|旦那|彼女|彼氏)",
        "奥さん|奥様|旦那|息子|娘(?:が|の|と|は)|子ども|子供|子の通院|長男|次男|長女|次女|実家|家庭の(?:都合|事情)|赤ちゃん|保育園|幼稚園|小学校|授業参観|介護|葬儀|お通夜|告別式|忌引",
        "結婚|離婚|入籍|婚活|彼女が|彼氏|恋人|恋愛|家里|爸爸|妈妈|父母|老婆|老公|孩子|儿子|女儿|女朋友|男朋友|结婚|离婚",
        // days off
        "有給|有休|年休|代休|振休|全休|半休|午前休|午後休|[AP]M ?休|休暇|お休み|休みです|明日休み|休ませ|休みを(?:と|取|頂|いただ)|欠勤|早退|遅刻|私用|私事|一時帰国|帰省|急用|リフレッシュ休",
        "请假|年假|病假|调休|回国|事假",
        // money
        "給料|給与|月給|年収|賞与|ボーナス|手取り|昇給|昇格|降格|査定|住民税|年末調整|源泉徴収|確定申告|ローン(?:を|が|の返)|借金|貯金|家賃|投資信託|NISA|株(?:価が|を買|で儲)|宝くじ",
        "工资|薪水|奖金|年终奖|房租|房贷|贷款买|炒股|存款",
        // the person at work
        "退職|転職|内定辞退|休職|復職|解雇|人事評価|(?:評価|目標|配属)面談|面談(?:で|の内容)|1on1で|パワハラ|セクハラ|ハラスメント|在職証明|在留(?:カード|資格|期間)|ビザ(?:の|を|が|更新)|永住",
        "マイナンバー|履歴書|住民票|コミュニケーション能力|未経験|勤務態度|性格|人柄|成長の余地|面接|候補者|辞めたい|辞める(?:こと|つもり|らしい)|离职|辞职|跳槽|转职|换工作|签证|在留卡",
    ])
});

/// Eating out, travel, hobbies: private, unless it is about organizing an event (EVENT).
static LEISURE: LazyLock<Regex> = LazyLock::new(|| {
    any(&[
        "飲み会|飲みに(?:行|い)|飲もう|二次会|忘年会|新年会|歓迎会|送別会|歓送迎会|懇親会|打ち上げ|ランチ|昼ごはん|昼ご飯|お昼(?:を|ご|食|行|一緒)|晩ごはん|夕飯|居酒屋|焼肉|ラーメン|寿司",
        "食べに(?:行|い)|食べ放題|アルコール|お酒|ビール|二日酔い|誕生日|旅行|引っ越|引越し|デート|合コン|吃饭|午饭|晚饭|喝酒|聚餐|聚会|生日|旅游|搬家|约会|火锅|年会",
        "競馬|パチンコ|麻雀|映画(?:を|見|館)|アニメ|漫画|推し|ライブ(?:に行|のチケ)|カラオケ|温泉|水族館|遊園地|ディズニー|筋トレ|ジム(?:に|で)|ゲーム(?:し|を|の話)|サウナ",
        "宗教|選挙|政治|电影|打游戏|健身|唱歌|演唱会|选举",
    ])
});

static EVENT: LazyLock<Regex> = LazyLock::new(|| any(&["忘年会|新年会|懇親会|歓迎会|送別会|歓送迎会|打ち上げ|二次会|年会|团建"]));

/// Chatter, feelings and talk about people: private in a one-to-one chat.
static CHATTER: LazyLock<Regex> = LazyLock::new(|| {
    any(&[
        "[wｗ]{2,}|[ぁ-んァ-ヶ一-龠！？。][wｗ]$|笑$|笑[ 。！]|（笑）|\\(笑\\)|哈哈|嘿嘿|めっちゃ|まじ|マジ|やば|ムカつ|うざ|きもい|めんど|羨まし|うらやま|かわいい|イケメン|せこい|偉そう|言い方",
        "苦手|嫌い|大嫌|好きじゃ|好き(?:な人|です|だ)|上司|悪口|愚痴|噂|文句|仲(?:良|い|悪)|評価が?(?:高|低|悪|[SABCD])|[SABCD](?:評価|な気)|ストレス|疲れた|しんどい|つらい|辛い|眠い|寝(?:坊|る|て|た)|起きた|帰りたい",
        "週末|土日|休日|連休|正月|年末年始|クリスマス|お土産|美味し|おいし|うまい|食べ|飲ん|飲ま|お菓子|コーヒー|タバコ|喫煙|趣味|遊び|遊ぶ|内緒|秘密|言わないで|ここだけの話|プライベート|家(?:に|で|から|を出|帰)",
        "累死|好累|讨厌|烦死|周末|好吃|八卦|别告诉|秘密",
    ])
});

static WORK: LazyLock<Regex> = LazyLock::new(|| {
    any(&[
        r"(?-u:\b)[A-Z][A-Z0-9_]+-[0-9]+|(?-u:\b)[A-Z]{1,3}[0-9]{2,}",
        r"\.(?:xlsx?|docx?|pptx?|pdf|zip|csv|txt|ini|json|log|dll|exe|bat|cs|cpp|py|kt|java|xml|vsdx)(?-u:\b)",
        r"(?-u:\b)(?:jira|confluence|backlog|bitbucket|git|github|sonarqube|qtest|sql|api|sdk|dll|ocx|pos|url|bug|debug|build|release|merge|commit|branch|test|server|client|code|usb|lan|tcp|http|json|log|python|java|visual ?studio|vscode|docker|jenkins|mtg|firmware|fw|ic|qr|nfc|felica|emv|cpu|db|excel|pull ?request|pr|ui|pc|id)(?-u:\b)",
        "仕様|設計|実装|試験|テスト|検証|不具合|障害|バグ|エラー|ログ|リリース|改修|修正|レビュー|承認|プルリク|コミット|マージ|ブランチ|ソース|コード|プログラム|開発|環境|構築|設定|端末|決済|センタ|サーバ|ツール|アプリ|画面|機能|通信|接続|資材",
        "ファイル|フォルダ|資料|議事録|定例|朝会|夕会|会議|ミーティング|打ち合わせ|打合せ|案件|顧客|お客様|加盟店|納品|納期|見積|発注|契約書|請求|スケジュール|進捗|課題|タスク|チケット|要件|対応方針|手順|マニュアル|調査|解析|原因|再現|動作確認|確認結果",
        "依頼|問い合わせ|問合せ|申請|権限|アカウント|ライセンス|インストール|バージョン|アップデート|データ|テーブル|電文|署名|暗号|展示|パネル|研修",
        "报错|错误|日志|代码|测试|发布|需求|设计书|接口|部署|分支|合并|会议|项目|进度|客户|文档|权限|环境|版本",
    ])
});

const PASSWORD: &str = r"(?:(?-u:\b)(?:pass(?:word|wd|code)|pwd?|token|api[ _-]?key|secret)(?-u:\b)|パスワード|パスコード|暗証番号|トークン|apiキー|認証コード|密码|口令|验证码)";

/// "パスワードは abc123", "PW: x", "token abc123": what follows, in the characters passwords have.
static LABELLED: LazyLock<Regex> = LazyLock::new(|| {
    any(&[&format!(
        r#"({PASSWORD}[^\S\n]*(?:(?:は|が|:|：|=|→|/|是)\s*[「『"'(（]?|[「『"'(（]))([!-~]{{3,}})|({PASSWORD}\s+)([!-~]*[0-9][!-~]{{3,}}|[!-~]{{3,}}[0-9][!-~]*)"#
    )])
});
static MENTIONS_PASSWORD: LazyLock<Regex> = LazyLock::new(|| any(&[PASSWORD]));
/// A word on its own, or in quotes: what follows a message about a password.
static LONE_WORD: LazyLock<Regex> = LazyLock::new(|| any(&[r#"\A\s*[!-~]{4,64}\s*\z|[「『"'][!-~]{4,64}[」』"']"#]));

static KEYS: LazyLock<Regex> = LazyLock::new(|| {
    any(&[
        r"(?-u:\b)(?:sk|pk|rk|sqp|sqa|squ|ghp|gho|ghs|github_pat|glpat|xox[abprs]|AKIA|ASIA|AIza|ATATT|hf)[-_]?[A-Za-z0-9_-]{16,}",
        r"(?-u:\b)eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_.-]{10,}",
        r"(?s:-----BEGIN.*?(?:-----END[^-]*-----|\z))",
    ])
});
/// Long runs of letters and digits (checked for having both: a long word is no key).
static LONG_RUNS: LazyLock<Regex> = LazyLock::new(|| any(&[r"[A-Za-z0-9+_-]{32,}={0,2}"]));
static CONTACTS: LazyLock<Regex> = LazyLock::new(|| {
    any(&[r"([A-Za-z0-9._%+-]+@[A-Za-z0-9-]+\.[A-Za-z0-9.-]+)|(?:\+[0-9]{1,3}[- ]?|(?-u:\b)0)[0-9]{1,4}[- ][0-9]{1,4}[- ][0-9]{3,4}(?-u:\b)|(?-u:\b)0[789]0[0-9]{8}(?-u:\b)"])
});

static ADDRESS: LazyLock<Regex> = LazyLock::new(|| any(&[r"https?://[^\s)）」]+"]));
static ADDRESS_SECRET: LazyLock<Regex> =
    LazyLock::new(|| any(&[r"([?&;](?:[a-z_-]*token|sig|signature|[a-z_-]*key|password|passwd|pwd|secret|code|auth)=)[^&;\s]+|(://)[^/\s@]+@"]));

/// Passwords, keys, mail addresses and phone numbers blanked. An address keeps its long numbers
/// (they say which file or message it is, and opening it takes the user's own login), but not
/// what lets anybody in.
fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for address in ADDRESS.find_iter(text) {
        out.push_str(&redact_words(&text[from..address.start()]));
        let safe = ADDRESS_SECRET.replace_all(address.as_str(), |c: &Captures<'_>| match (c.get(1), c.get(2)) {
            (Some(name), _) => format!("{}{SECRET}", name.as_str()),
            _ => format!("://{SECRET}@"),
        });
        out.push_str(&KEYS.replace_all(&safe, SECRET));
        from = address.end();
    }
    out + &redact_words(&text[from..])
}

fn redact_words(text: &str) -> String {
    let text = LABELLED.replace_all(text, |c: &Captures<'_>| {
        let label = c.get(1).or(c.get(3)).map_or("", |m| m.as_str());
        format!("{label}{SECRET}")
    });
    let text = KEYS.replace_all(&text, SECRET);
    let text = LONG_RUNS.replace_all(&text, |c: &Captures<'_>| {
        let run = &c[0];
        let mixed = run.contains(|c: char| c.is_ascii_digit()) && run.contains(|c: char| c.is_ascii_alphabetic());
        if mixed { SECRET.to_string() } else { run.to_string() }
    });
    CONTACTS.replace_all(&text, |c: &Captures<'_>| if c.get(1).is_some() { "[mail address]" } else { "[phone number]" }).into_owned()
}

fn private(text: &str, event: bool) -> bool {
    let text = NOT_PRIVATE.replace_all(text, " ");
    PRIVATE.is_match(&text) || (!event && LEISURE.is_match(&text))
}

/// A chat's name that says it is not about work.
pub(super) fn private_name(name: &str) -> bool {
    private(name, EVENT.is_match(name))
}

/// Decide for every message of one chat (oldest first) what may be shown of it. `strict`: a
/// one-to-one chat, or one with a private name.
pub(super) fn review(messages: &mut [Draft], strict: bool) {
    if strict {
        hide_unless_work(messages);
    } else {
        messages.iter_mut().for_each(take_out_private_lines);
    }
    // Whose password it is was said a message or two before.
    let mut asked: Option<(usize, i64)> = None;
    for (i, message) in messages.iter_mut().enumerate() {
        let near = asked.is_some_and(|(at, when)| i - at <= 3 && message.at - when <= 10 * MINUTE);
        if MENTIONS_PASSWORD.is_match(&message.text) {
            asked = Some((i, message.at));
        }
        if near {
            message.text = LONE_WORD.replace_all(&message.text, SECRET).into_owned();
        }
        message.subject = redact(&message.subject);
        message.text = redact(&message.text);
    }
}

fn hide_unless_work(messages: &mut [Draft]) {
    struct Signs {
        at: i64,
        private: bool,
        work: bool,
    }
    let signs: Vec<Signs> = messages
        .iter()
        .map(|m| {
            let whole = format!("{}\n{}", m.subject, m.text);
            Signs { at: m.at, private: private(&whole, false) || CHATTER.is_match(&NOT_PRIVATE.replace_all(&whole, " ")), work: WORK.is_match(&whole) }
        })
        .collect();
    let near = |i: usize, count: usize, minutes: i64, sign: fn(&Signs) -> bool| {
        let around = &signs[i.saturating_sub(count)..signs.len().min(i + count + 1)];
        around.iter().any(|other| (other.at - signs[i].at).abs() <= minutes * MINUTE && sign(other))
    };
    for (i, message) in messages.iter_mut().enumerate() {
        // Without a sign of its own it is what the messages around it are.
        let by_itself = signs[i].work;
        let of_work = by_itself || (!near(i, 5, 30, |s| s.private) && near(i, 3, 15, |s| s.work));
        message.hidden = signs[i].private || !of_work;
    }
}

fn take_out_private_lines(message: &mut Draft) {
    let event = EVENT.is_match(&message.subject) || EVENT.is_match(&message.text);
    if private(&message.subject, event) {
        message.subject.clear();
    }
    let lines: Vec<&str> = message.text.lines().collect();
    let mut out: Vec<bool> = lines.iter().map(|line| private(line, event)).collect();
    if !out.contains(&true) {
        return;
    }
    // A line without a sign of work next to a private one goes on about the same thing: down, then up.
    for i in 1..lines.len() {
        out[i] |= out[i - 1] && !WORK.is_match(lines[i]);
    }
    for i in (1..lines.len()).rev() {
        out[i - 1] |= out[i] && !WORK.is_match(lines[i - 1]);
    }
    let kept: Vec<&str> = lines.iter().zip(&out).filter(|(_, out)| !**out).map(|(line, _)| *line).collect();
    // What is left of "sorry, ... / see you tomorrow" says nothing: the message goes, and its text
    // stays only to count it when a search would have found it.
    if !kept.iter().any(|line| WORK.is_match(line)) {
        message.hidden = true;
        return;
    }
    message.text = format!("{}\n{LEFT_OUT}", kept.join("\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reviewed(texts: &[&str], strict: bool) -> Vec<Draft> {
        let mut drafts: Vec<Draft> =
            texts.iter().enumerate().map(|(i, text)| Draft { at: i as i64 * MINUTE, text: text.to_string(), ..Draft::default() }).collect();
        review(&mut drafts, strict);
        drafts
    }

    fn hidden(texts: &[&str], strict: bool) -> Vec<bool> {
        reviewed(texts, strict).iter().map(|d| d.hidden).collect()
    }

    #[test]
    fn work_words_with_a_private_one_inside_stay() {
        for text in [
            "ブランチを切りました",
            "発生日時 2030/01/05",
            "アップデートが終わりました",
            "端末の発熱対策",
            "不具合が悪化",
            "家族カードの判定",
            "推し進める",
            "子プロセスが落ちる",
            "薬局向けPOSの試験",
            "親チケットに紐づけ",
        ] {
            assert!(!private(text, false), "{text}");
        }
    }

    #[test]
    fn private_messages_are_hidden() {
        for text in [
            "体調不良のため休みます",
            "お父さんが病気で",
            "明日は有給です",
            "飲み会どうする",
            "給料いくら",
            "子供の通院のため",
            "转职的事别告诉别人",
            "今天身体不舒服",
            "頭がずきずき痛い",
            "本日全休です",
        ] {
            assert_eq!(hidden(&[text], false), [true], "{text}");
            assert_eq!(hidden(&[text], true), [true], "{text}");
        }
    }

    #[test]
    fn only_the_private_lines_go_outside_one_to_one_chats() {
        let plan = &reviewed(&["テレワーク開始します\n家族の用事で中抜けします\n■予定\n・X20の結合試験"], false)[0];
        assert!(!plan.hidden);
        assert_eq!(plan.text, format!("・X20の結合試験\n{LEFT_OUT}"));
        // What goes on about it on the next line goes with it; work further on stays.
        let sick = &reviewed(&["レビューは済みました\n頭痛がします\n少し席を外します\n・ログ調査"], false)[0];
        assert_eq!(sick.text, format!("レビューは済みました\n・ログ調査\n{LEFT_OUT}"));
        // Nothing about work is left: all of it goes. In a one-to-one chat it always does.
        assert_eq!(hidden(&["申し訳ありません\n頭痛で遅れます\nよろしくお願いします"], false), [true]);
        assert_eq!(hidden(&["頭痛がします\nX20の試験は明日やります"], true), [true]);
    }

    #[test]
    fn organizing_an_event_is_work_outside_one_to_one_chats() {
        assert_eq!(hidden(&["忘年会の予算案を共有します", "忘年会の会場は居酒屋と水族館で比べています", "居酒屋行こう"], false), [false, false, true]);
        assert_eq!(hidden(&["忘年会の予算案を共有します"], true), [true]);
        // Being ill is private in a message about an event as well.
        assert_eq!(hidden(&["体調不良で忘年会は欠席します"], false), [true]);
    }

    #[test]
    fn one_to_one_chats_need_a_sign_of_work() {
        // "OK" is what is around it.
        assert_eq!(hidden(&["ログを送ります", "了解です"], true), [false, false]);
        assert_eq!(hidden(&["了解です"], true), [true]);
        assert_eq!(hidden(&["昨日の映画を見た", "どうだった", "ログを送ります"], true), [true, true, false]);
        // Hours later it is another talk.
        let mut drafts = vec![Draft { text: "ログを送ります".into(), ..Draft::default() }, Draft { at: 180 * MINUTE, text: "そうなんだ".into(), ..Draft::default() }];
        review(&mut drafts, true);
        assert!(!drafts[0].hidden && drafts[1].hidden);
    }

    #[test]
    fn secrets_and_contacts_are_blanked() {
        // Put together here: what looks like a key in the source would be taken for one.
        let key = format!("sk-{}", "a1b2c3d4".repeat(4));
        let project = format!("projectKey=sqp_{}", "0f".repeat(20));
        for text in [&key, &project, "パスワードは Abc12345! です", "PW: hogehoge", "token abc12345", "パスワード「tmpabc」です", &"A9".repeat(20)] {
            let blank = redact(text);
            assert!(blank.contains(SECRET), "{blank}");
            assert!(!["a1b2", "0f0f", "Abc1", "hoge", "abc1", "tmpabc", "A9A9"].iter().any(|part| blank.contains(part)), "{blank}");
        }
        assert_eq!(redact("taro@example.com / 090-1234-5678 / 09012345678"), "[mail address] / [phone number] / [phone number]");
        for plain in ["パスワードを変更してください", "token limit", "password required", "2026-12-23 10:30", "ABC_DEF-344", "a_very_long_function_name_without_any_digits"] {
            assert_eq!(redact(plain), plain);
        }
        // An address keeps what it points to, not what opens it.
        let long = "a1b2c3d4".repeat(5);
        for address in [format!("https://example.com/l/message/19:{long}@thread.v2/17"), format!("見て https://example.com/:x:/s/a/{long}?e=1 です")] {
            assert_eq!(redact(&address), address);
        }
        assert_eq!(redact(&format!("https://example.com/a?id=1&access_token={long}&x=2")), "https://example.com/a?id=1&access_token=[secret]&x=2");
        assert_eq!(redact("https://me:pass@example.com/a"), "https://[secret]@example.com/a");
        assert!(!redact(&format!("https://example.com/{key}")).contains("a1b2"));
        // The password alone, right after it was asked for.
        let talk = reviewed(&["パスワードは何ですか", "hogehoge", "ログの件ですが", "ok"], false);
        assert_eq!(talk[1].text, SECRET);
        assert_eq!(talk[2].text, "ログの件ですが");
        assert_eq!(reviewed(&["hogehoge"], false)[0].text, "hogehoge");
    }

    #[test]
    fn a_private_name_is_known() {
        assert!(private_name("同期飲み会") && private_name("ランチ部"));
        assert!(!private_name("忘年会準備") && !private_name("X20 開発"));
    }
}
