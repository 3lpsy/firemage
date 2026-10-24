use anyhow::ensure;

pub(super) fn normalize(mut words: Vec<String>) -> anyhow::Result<Vec<String>> {
    if words.len() == 4
        && matches!(words[0].as_str(), "add" | "flush")
        && words[1] == "table"
        && matches!(words[2].as_str(), "netdev" | "inet")
    {
        return Ok(words);
    }
    if words.starts_with(&["ether".into(), "type".into(), "arp".into(), "arp".into()]) {
        words.drain(..3);
    }
    // nft prints its implicit five-packet burst for the renderer's packet-rate log form.
    while let Some(position) = words.windows(4).position(|window| {
        window[0] == "limit"
            && window[1] == "rate"
            && window[2].ends_with("/second")
            && window[3] == "log"
    }) {
        words.splice(
            position + 3..position + 3,
            ["burst".into(), "5".into(), "packets".into()],
        );
    }
    for position in 0..words.len() {
        if words
            .get(position.wrapping_sub(1))
            .is_some_and(|word| matches!(word.as_str(), "l4proto" | "protocol"))
        {
            words[position] = match words[position].as_str() {
                "tcp" => "6",
                "udp" => "17",
                "ipv6-icmp" => "58",
                other => other,
            }
            .to_owned();
        }
        words[position] = match words[position].as_str() {
            "destination-unreachable" => "1",
            "packet-too-big" => "2",
            "time-exceeded" => "3",
            "parameter-problem" => "4",
            other => other,
        }
        .to_owned();
    }
    // Numeric listing can retain this redundant ICMP family discriminator; normalize that exact form.
    let discriminator = ["meta", "l4proto", "58", "icmpv6"];
    while let Some(position) = words
        .windows(4)
        .position(|window| window.iter().map(String::as_str).eq(discriminator))
    {
        words.drain(position..position + 3);
    }
    for position in 2..words.len() {
        if words[position - 2] == "exthdr"
            && matches!(words[position - 1].as_str(), "rt" | "frag")
            && words[position] == "exists"
        {
            words[position] = "1".into();
        }
        if words[position - 2] == "ct"
            && words[position - 1] == "state"
            && words[position] == "related"
        {
            words[position] = "0x4".into();
        }
        if words[position - 2] == "nfproto"
            && words[position - 1] == "!="
            && words[position] == "ipv6"
        {
            words[position] = "10".into();
        }
    }
    let tcp = words.windows(2).any(|window| {
        window[0] == "tcp" && matches!(window[1].as_str(), "flags" | "sport" | "dport")
    });
    if tcp {
        for word in &mut words {
            *word = match word.as_str() {
                "syn" => "0x2",
                "(syn" => "(0x2",
                "ack)" => "0x10)",
                _ => word,
            }
            .to_owned();
        }
        while let Some(position) = words
            .windows(3)
            .position(|window| window == ["meta", "l4proto", "6"])
        {
            words.drain(position..position + 3);
        }
        for position in 0..words.len().saturating_sub(1) {
            if words[position] == "th" && matches!(words[position + 1].as_str(), "sport" | "dport")
            {
                words[position] = "tcp".into();
            }
        }
    }
    ensure!(
        !words.iter().any(|word| matches!(
            word.as_str(),
            "include" | "define" | "add" | "delete" | "flush" | "insert" | "replace"
        )),
        "unknown legacy firewall statement"
    );
    Ok(words)
}
