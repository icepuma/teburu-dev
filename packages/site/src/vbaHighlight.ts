// Display only. The WASM compiler handles validity, including incomplete drafts.
const keywords = new Set(
    `alias and append as attribute base binary byref byval call case class close compare
    const database declare dim do each else elseif end enum eqv erase error event exit explicit
    for friend function get gosub goto if imp implements in input is let lib like loop me mod module
    new next not on open option optional or output paramarray preserve print private property put public ptrsafe
    raiseevent redim resume return select set static step stop sub then to type until wend
    while with withevents write xor`.split(/\s+/),
)
const types = new Set(
    `boolean byte currency date decimal double integer long longlong longptr object
    single string variant`.split(/\s+/),
)

// Match whole strings, bracketed names and comments before looking inside them.
const tokens =
    /(?<comment>'[^\n]*|(?:^|:)[ \t]*rem(?=\s|$)[^\n]*)|"(?:[^"\n]|"")*"?|\[[^\]\n]*\]?|#[ \t]*\d[^#"\n]*#|&h[\da-f]+&?|&o[0-7]+&?|(?:\d+\.?\d*|\.\d+)(?:[ed][+-]?\d+)?[%&!#@]?|[\p{L}_][\p{L}\p{M}\d_]*/gimu

export function highlightVba(source: string) {
    const runs: { text: string; kind: string }[] = []
    let end = 0
    let previous = ''
    for (const match of source.matchAll(tokens)) {
        const text = match[0]
        const word = text.toLowerCase()
        let kind = ''
        if (match.groups?.comment) kind = 'comment'
        else if (text.startsWith('"')) kind = 'string'
        else if (/^[#&.\d]|^(true|false|nothing|null|empty)$/.test(word)) kind = 'literal'
        else if (keywords.has(word)) kind = 'keyword'
        else if (types.has(word)) kind = 'type'
        else if (
            previous === 'function' ||
            previous === 'sub' ||
            source[match.index + text.length] === '(' ||
            word === 'freefile' ||
            word === 'msgbox' ||
            word === 'inputbox'
        )
            kind = 'procedure'
        previous = word
        if (!kind) continue
        if (match.index > end) runs.push({ text: source.slice(end, match.index), kind: '' })
        runs.push({ text, kind })
        end = match.index + text.length
    }
    if (end < source.length) runs.push({ text: source.slice(end), kind: '' })
    return runs
}
