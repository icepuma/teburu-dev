import type { CSSProperties } from 'vue'
import type { CellStyles, StyleColor } from '../../teburu-wasm'

const builtins: Record<number, string> = {
    0: 'General',
    1: '0',
    2: '0.00',
    3: '#,##0',
    4: '#,##0.00',
    5: '"$"#,##0',
    6: '"$"#,##0;[Red]("$"#,##0)',
    7: '"$"#,##0.00',
    8: '"$"#,##0.00;[Red]("$"#,##0.00)',
    9: '0%',
    10: '0.00%',
    11: '0.00E+00',
    12: '# ?/?',
    13: '# ??/??',
    14: 'm/d/yy',
    15: 'd-mmm-yy',
    16: 'd-mmm',
    17: 'mmm-yy',
    18: 'h:mm AM/PM',
    19: 'h:mm:ss AM/PM',
    20: 'h:mm',
    21: 'h:mm:ss',
    22: 'm/d/yy h:mm',
    37: '#,##0;(#,##0)',
    38: '#,##0;[Red](#,##0)',
    39: '#,##0.00;(#,##0.00)',
    40: '#,##0.00;[Red](#,##0.00)',
    45: 'mm:ss',
    46: '[h]:mm:ss',
    47: 'mmss.0',
    48: '##0.0E+0',
}

const palette = [
    0, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0xffff00, 0xff00ff, 0x00ffff, 0, 0xffffff, 0xff0000,
    0x00ff00, 0x0000ff, 0xffff00, 0xff00ff, 0x00ffff, 0x800000, 0x008000, 0x000080, 0x808000,
    0x800080, 0x008080, 0xc0c0c0, 0x808080, 0x9999ff, 0x993366, 0xffffcc, 0xccffff, 0x660066,
    0xff8080, 0x0066cc, 0xccccff, 0x000080, 0xff00ff, 0xffff00, 0x00ffff, 0x800080, 0x800000,
    0x008080, 0x0000ff, 0x00ccff, 0xccffff, 0xccffcc, 0xffff99, 0x99ccff, 0xff99cc, 0xcc99ff,
    0xffcc99, 0x3366ff, 0x33cccc, 0x99cc00, 0xffcc00, 0xff9900, 0xff6600, 0x666699, 0x969696,
    0x003366, 0x339966, 0x003300, 0x333300, 0x993300, 0x993366, 0x333399, 0x333333,
]

function color(ref: StyleColor | null | undefined, theme: CellStyles['theme']) {
    if (!ref) return
    const rgb = ref.rgb ?? theme[ref.theme ?? -1] ?? palette[ref.indexed ?? -1]
    if (rgb == null) return
    const channels = [(rgb >> 16) & 255, (rgb >> 8) & 255, rgb & 255]
    // Excel changes HSL lightness while keeping hue and saturation fixed.
    const light = (Math.min(...channels) + Math.max(...channels)) / 2
    const rawTint = ref.tint ?? 0
    const tint = Number.isNaN(rawTint) ? 0 : Math.max(-1, Math.min(1, rawTint))
    const next = light + tint * (tint < 0 ? light : 255 - light)
    const scale = Math.min(next, 255 - next) / (Math.min(light, 255 - light) || 1)
    return (
        '#' +
        channels
            .map((v) =>
                Math.max(0, Math.min(255, Math.round(next + (v - light) * scale)))
                    .toString(16)
                    .padStart(2, '0'),
            )
            .join('')
    )
}

const lines = new Map([
    ['thin', '1px solid'],
    ['hair', '1px solid'],
    ['medium', '2px solid'],
    ['thick', '3px solid'],
    ['double', '3px double'],
    ['dotted', '1px dotted'],
    ['dashed', '1px dashed'],
    ['dashDot', '1px dashed'],
    ['dashDotDot', '1px dashed'],
    ['mediumDashed', '2px dashed'],
    ['mediumDashDot', '2px dashed'],
    ['mediumDashDotDot', '2px dashed'],
])

export function gridStyles(table: CellStyles) {
    return table.formats.map((xf) => {
        const font = table.fonts[xf.font]
        const fill = color(table.fills[xf.fill], table.theme)
        const ink = color(font?.color, table.theme)
        const css: CSSProperties = {}
        if (fill || (ink && ink !== '#000000')) {
            css.backgroundColor = fill ?? '#ffffff'
            css.color = ink ?? '#000000'
        }
        if (font?.bold) css.fontWeight = '700'
        if (font?.italic) css.fontStyle = 'italic'
        if (font?.underline || font?.strike)
            css.textDecorationLine = [font.underline && 'underline', font.strike && 'line-through']
                .filter(Boolean)
                .join(' ')
        if (font?.size) css.fontSize = Math.max(6, Math.min(48, font.size)) + 'pt'
        if (font?.name && /^[\p{L}\p{N} ._-]{1,80}$/u.test(font.name))
            css.fontFamily = '"' + font.name + '", sans-serif'
        if (
            xf.horizontal === 'center' ||
            xf.horizontal === 'right' ||
            xf.horizontal === 'left' ||
            xf.horizontal === 'justify'
        )
            css.textAlign = xf.horizontal
        if (xf.vertical === 'top' || xf.vertical === 'bottom' || xf.vertical === 'center')
            css.alignContent =
                xf.vertical === 'top' ? 'start' : xf.vertical === 'bottom' ? 'end' : 'center'
        if (xf.wrap) {
            css.whiteSpace = 'pre-wrap'
            css.overflowWrap = 'anywhere'
        }
        const edges = ['borderTop', 'borderRight', 'borderBottom', 'borderLeft'] as const
        table.borders[xf.border]?.forEach((edge, index) => {
            const line = lines.get(edge.style ?? '')
            if (line)
                css[edges[index]!] = line + ' ' + (color(edge.color, table.theme) ?? 'currentColor')
        })
        const code = table.numbers[xf.number] ?? builtins[xf.number]
        // Bound fraction approximation work for untrusted custom formats.
        if (!code || code.length > 255) return { css }
        const slash = code.indexOf('/')
        if (slash >= 0 && (code.slice(slash).match(/[?#0]/g)?.length ?? 0) > 3) return { css }
        return { css, code }
    })
}
