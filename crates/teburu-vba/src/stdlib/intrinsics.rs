use super::{BUILTIN_FUNCTION_NAMES, Value};

/// Returns the canonical sorted runtime builtin names handled by this crate.
#[must_use]
pub(crate) const fn builtin_function_names() -> &'static [&'static str] {
    BUILTIN_FUNCTION_NAMES
}

/// Returns whether `lower_name` names a built-in runtime function handled by
/// this slice (including capability-gated file functions).
#[must_use]
pub(crate) fn is_builtin_function(lower_name: &str) -> bool {
    BUILTIN_FUNCTION_NAMES.binary_search(&lower_name).is_ok()
}

/// Returns whether `lower_name` is a builtin function or intrinsic constant.
#[must_use]
pub(crate) fn is_builtin_name(lower_name: &str) -> bool {
    is_builtin_function(lower_name) || intrinsic_constant(lower_name).is_some()
}

/// Returns whether `lower_name` is a built-in type name.
#[must_use]
pub(crate) fn is_builtin_type(lower_name: &str) -> bool {
    matches!(
        lower_name,
        "empty"
            | "null"
            | "boolean"
            | "bool"
            | "byte"
            | "integer"
            | "long"
            | "longlong"
            | "longptr"
            | "single"
            | "double"
            | "currency"
            | "decimal"
            | "date"
            | "string"
            | "variant"
            | "object"
            | "collection"
    )
}

/// VBA intrinsic constants (deterministic fixed values).
#[must_use]
#[expect(
    clippy::match_same_arms,
    reason = "intrinsic constants are grouped by VBA/Excel constant family for readability"
)]
pub(crate) fn intrinsic_constant(lower_name: &str) -> Option<Value> {
    Some(match lower_name {
        "vbcrlf" => Value::String("\r\n".to_string()),
        "vbcr" => Value::String("\r".to_string()),
        "vblf" => Value::String("\n".to_string()),
        "vbtab" => Value::String("\t".to_string()),
        "vbnullstring" => Value::String(String::new()),
        "vbnullchar" => Value::String("\0".to_string()),
        "vbback" => Value::String("\u{0008}".to_string()),
        "vbformfeed" => Value::String("\u{000C}".to_string()),
        "vbverticaltab" => Value::String("\u{000B}".to_string()),
        "vbobjecterror" => Value::Long(-2_147_221_504),
        "vbempty" => Value::Long(0),
        "vbnull" => Value::Long(1),
        "vbinteger" => Value::Long(2),
        "vblong" => Value::Long(3),
        "vbsingle" => Value::Long(4),
        "vbdouble" => Value::Long(5),
        "vbcurrency" => Value::Long(6),
        "vbdate" => Value::Long(7),
        "vbstring" => Value::Long(8),
        "vbobject" => Value::Long(9),
        "vberror" => Value::Long(10),
        "vbboolean" => Value::Long(11),
        "vbvariant" => Value::Long(12),
        "vbdataobject" => Value::Long(13),
        "vbdecimal" => Value::Long(14),
        "vbbyte" => Value::Long(17),
        "vbarray" => Value::Long(0x2000),
        "vbok" => Value::Long(1),
        "vbcancel" => Value::Long(2),
        "vbabort" => Value::Long(3),
        "vbretry" => Value::Long(4),
        "vbignore" => Value::Long(5),
        "vbyes" => Value::Long(6),
        "vbno" => Value::Long(7),
        "vbokonly" => Value::Long(0),
        "vbokcancel" => Value::Long(1),
        "vbabortretryignore" => Value::Long(2),
        "vbyesnocancel" => Value::Long(3),
        "vbyesno" => Value::Long(4),
        "vbretrycancel" => Value::Long(5),
        "vbcritical" => Value::Long(16),
        "vbquestion" => Value::Long(32),
        "vbexclamation" => Value::Long(48),
        "vbinformation" => Value::Long(64),
        "vbgeneraldate" => Value::Long(0),
        "vblongdate" => Value::Long(1),
        "vbshortdate" => Value::Long(2),
        "vblongtime" => Value::Long(3),
        "vbshorttime" => Value::Long(4),
        "vbsunday" => Value::Long(1),
        "vbmonday" => Value::Long(2),
        "vbtuesday" => Value::Long(3),
        "vbwednesday" => Value::Long(4),
        "vbthursday" => Value::Long(5),
        "vbfriday" => Value::Long(6),
        "vbsaturday" => Value::Long(7),
        "vbfirstjan1" => Value::Long(1),
        "vbfirstfourdays" => Value::Long(2),
        "vbfirstfullweek" => Value::Long(3),
        "vbbinarycompare" => Value::Long(0),
        "vbtextcompare" => Value::Long(1),
        "vbdatabasecompare" => Value::Long(2),
        "vbuppercase" => Value::Long(1),
        "vblowercase" => Value::Long(2),
        "vbpropercase" => Value::Long(3),
        "vbunicode" => Value::Long(64),
        "vbfromunicode" => Value::Long(128),
        "vbtrue" | "msotrue" => Value::Long(-1),
        "vbfalse" | "msofalse" => Value::Long(0),
        "vbusedefault" => Value::Long(-2),
        "vbdefaultbutton1" => Value::Long(0),
        "vbdefaultbutton2" => Value::Long(256),
        "vbdefaultbutton3" => Value::Long(512),
        "vbdefaultbutton4" => Value::Long(768),
        "vbapplicationmodal" => Value::Long(0),
        "vbnormal" => Value::Long(0),
        "vbreadonly" => Value::Long(1),
        "vbhidden" => Value::Long(2),
        "vbsystem" => Value::Long(4),
        "vbdirectory" => Value::Long(16),
        "vbarchive" => Value::Long(32),
        "vbsystemmodal" => Value::Long(4096),
        "vbmsgboxhelp" => Value::Long(16384),
        "vbmsgboxforeground" => Value::Long(65536),
        "vbmsgboxright" => Value::Long(524_288),
        "vbmsgboxrtlreading" => Value::Long(1_048_576),
        // Common Excel object-model enum constants (xl*/mso*) available in
        // VBA host projects without explicit Const declarations.
        "xlcalculationautomatic" => Value::Long(-4105),
        "xlcalculationmanual" => Value::Long(-4135),
        "xlcalculationsemiautomatic" => Value::Long(2),
        "xldisabled" => Value::Long(0),
        "xlerrorhandler" => Value::Long(2),
        "xlinterrupt" | "xla1" | "xlwhole" | "xlbyrows" | "xlnext" | "xland" | "xlrows" => {
            Value::Long(1)
        }
        "xlpart" | "xlbycolumns" | "xlprevious" | "xlor" | "xlcolumns" => Value::Long(2),
        "xlvalues" => Value::Long(-4163),
        "xlformulas" | "xlcelltypeformulas" => Value::Long(-4123),
        "xlcelltypeconstants" | "xltextvalues" => Value::Long(2),
        "xlcelltypeblanks" | "xllogical" => Value::Long(4),
        "xlcelltypelastcell" => Value::Long(11),
        "xlcelltypecomments" | "xlcomments" => Value::Long(-4144),
        "xlcelltypeallformatconditions" => Value::Long(-4172),
        "xlcelltypesameformatconditions" => Value::Long(-4173),
        "xlcelltypeallvalidation" => Value::Long(-4174),
        "xlcelltypesamevalidation" => Value::Long(-4175),
        "msogroup" => Value::Long(6),
        "xlfilterinplace" => Value::Long(1),
        "xlfiltercopy" => Value::Long(2),
        "xlcelltypevisible" => Value::Long(12),
        "xlerrors" => Value::Long(16),
        "xlnumbers" => Value::Long(1),
        "xlr1c1" => Value::Long(-4150),
        "xlnormal" => Value::Long(-4143),
        "xlminimized" => Value::Long(-4140),
        "xlmaximized" => Value::Long(-4137),
        "xltotalscalculationnone" => Value::Long(0),
        "xltotalscalculationsum" => Value::Long(1),
        "xltotalscalculationaverage" => Value::Long(2),
        "xltotalscalculationcount" => Value::Long(3),
        "xltotalscalculationcountnums" => Value::Long(4),
        "xltotalscalculationmin" => Value::Long(5),
        "xltotalscalculationmax" => Value::Long(6),
        "xltotalscalculationstddev" => Value::Long(7),
        "xltotalscalculationvar" => Value::Long(8),
        "xltotalscalculationcustom" => Value::Long(9),
        "xlsortonvalues" | "xlsortnormal" => Value::Long(0),
        "xltoptobottom"
        | "xlsortcolumns"
        | "xlpinyin"
        | "xlsortoncellcolor"
        | "xlsorttextasnumbers" => Value::Long(1),
        "xllefttoright" | "xlsortrows" | "xlstroke" | "xlsortonfontcolor" => Value::Long(2),
        "xlsortonicon" => Value::Long(3),
        "xlascending" => Value::Long(1),
        "xldescending" => Value::Long(2),
        "xlguess" => Value::Long(0),
        "xlyes" => Value::Long(1),
        "xlno" => Value::Long(2),
        "xlnone" => Value::Long(-4142),
        "xlcolorindexnone" => Value::Long(-4142),
        "xlcolorindexautomatic" => Value::Long(-4105),
        "xledgeleft" => Value::Long(7),
        "xledgetop" => Value::Long(8),
        "xledgebottom" => Value::Long(9),
        "xledgeright" => Value::Long(10),
        "xlinsidevertical" => Value::Long(11),
        "xlinsidehorizontal" => Value::Long(12),
        "xldiagonaldow" => Value::Long(5),
        "xldiagonalup" => Value::Long(6),
        "xlcontinuous" => Value::Long(1),
        "xldash" => Value::Long(2),
        "xldot" => Value::Long(3),
        "xldashdot" => Value::Long(4),
        "xldashdotdot" => Value::Long(5),
        "xldouble" => Value::Long(-4115),
        "xlhairline" => Value::Long(1),
        "xlthin" => Value::Long(2),
        "xlmedium" => Value::Long(-4138),
        "xlthick" => Value::Long(4),
        "xlsolid" => Value::Long(1),
        "xlpatternnone" => Value::Long(-4142),
        "xlpatternsolid" => Value::Long(1),
        "xlpatterngray50" => Value::Long(-4125),
        "xlpatterngray75" => Value::Long(-4126),
        "xlpatterngray25" => Value::Long(-4124),
        "xlsheetvisible" => Value::Long(-1),
        "xlsheethidden" => Value::Long(0),
        "xlsheetveryhidden" => Value::Long(2),
        "xlvalidateinputonly" => Value::Long(0),
        "xlvalidatewhole" => Value::Long(1),
        "xlvalidatedecimal" => Value::Long(2),
        "xlvalidatelist" => Value::Long(3),
        "xlvalidatedate" => Value::Long(4),
        "xlvalidatetime" => Value::Long(5),
        "xlvalidatetextlength" => Value::Long(6),
        "xlvalidatecustom" => Value::Long(7),
        "xlbetween" => Value::Long(1),
        "xlnotbetween" => Value::Long(2),
        "xlequal" => Value::Long(3),
        "xlnotequal" => Value::Long(4),
        "xlgreater" => Value::Long(5),
        "xlless" => Value::Long(6),
        "xlgreaterequal" => Value::Long(7),
        "xllessequal" => Value::Long(8),
        "xlvalidalertstop" => Value::Long(1),
        "xlvalidalertwarning" => Value::Long(2),
        "xlvalidalertinformation" => Value::Long(2),
        "xlreplaceformula" | "xltypepdf" | "msosegmentline" | "msoeditingauto" => Value::Long(0),
        "xlreplaceformula2"
        | "xltypexps"
        | "xlarrangestyletiled"
        | "msogradienthorizontal"
        | "msosegmentcurve"
        | "msoeditingcorner" => Value::Long(1),
        "msogradientvertical" | "msoeditingsmooth" => Value::Long(2),
        "xlcolorscale" | "msofillgradient" | "msogradientdiagonalup" | "msoeditingsymmetric" => {
            Value::Long(3)
        }
        "xldatabar" | "msofilltextured" | "msogradientdiagonaldown" => Value::Long(4),
        "msogradientfromcorner" | "msofreeform" => Value::Long(5),
        "xliconsets" | "xliconset" | "msofillpicture" | "msogradientfromtitle" => Value::Long(6),
        "xlarrangestylecascade" | "msogradientfromcenter" => Value::Long(7),
        "xlarrangestylehorizontal" => Value::Long(-4128),
        "xlarrangestylevertical" => Value::Long(-4166),
        "xlworksheet" => Value::Long(-4167),
        "xlcellvalue" => Value::Long(1),
        "xlexpression" => Value::Long(2),
        "xlcolumnclustered" => Value::Long(51),
        "xlline" => Value::Long(4),
        "xlpie" => Value::Long(5),
        "xlxyscatter" => Value::Long(-4169),
        "xldefault" => Value::Long(-4100),
        "msocomment" => Value::Long(4),
        "msoautoshape" | "msofillsolid" => Value::Long(1),
        "msotextbox" => Value::Long(17),
        "msochart" => Value::Long(3),
        "msoline" => Value::Long(9),
        "msopatternmixed"
        | "msolinestylemixed"
        | "msolinedashstylemixed"
        | "msoarrowheadstylemixed"
        | "msoarrowheadwidthmixed"
        | "msoarrowheadlengthmixed" => Value::Long(-2),
        "xlcreatorexcel" => Value::Long(i32::from_be_bytes(*b"XCEL")),
        "msolinesolid" | "msolinesingle" | "msoarrowheadnone" | "msoarrowheadshort"
        | "msoarrowheadnarrow" | "msopattern5percent" => Value::Long(1),
        "msolinesquaredot"
        | "msolinethinthin"
        | "msoarrowheadtriangle"
        | "msoarrowheadlengthmedium"
        | "msoarrowheadwidthmedium"
        | "msopattern10percent"
        | "msofillpatterned" => Value::Long(2),
        "msolinerounddot"
        | "msolinethinthick"
        | "msoarrowheadopen"
        | "msoarrowheadlong"
        | "msoarrowheadwide"
        | "msopattern20percent" => Value::Long(3),
        "msolinedash" | "msolinethickthin" | "msoarrowheadstealth" | "msopattern25percent" => {
            Value::Long(4)
        }
        "msolinedashdot"
        | "msolinethickbetweenthin"
        | "msoarrowheaddiamond"
        | "msopattern30percent" => Value::Long(5),
        "msolinedashdotdot" | "msoarrowheadoval" | "msopattern40percent" => Value::Long(6),
        "msolinelongdash" | "msopattern50percent" => Value::Long(7),
        "msolinelongdashdot" | "msopattern60percent" => Value::Long(8),
        "msopattern70percent" => Value::Long(9),
        "msopattern75percent" => Value::Long(10),
        "msopattern80percent" => Value::Long(11),
        "msopattern90percent" => Value::Long(12),
        "msopatterndarkhorizontal" => Value::Long(13),
        "msopatterndarkvertical" => Value::Long(14),
        "msopatterndarkdownwarddiagonal" => Value::Long(15),
        "msopatterndarkupwarddiagonal" => Value::Long(16),
        "msopatternsmallcheckerboard" => Value::Long(17),
        "msopatterntrellis" => Value::Long(18),
        "msopatternlighthorizontal" => Value::Long(19),
        "msopatternlightvertical" => Value::Long(20),
        "msopatternlightdownwarddiagonal" => Value::Long(21),
        "msopatternlightupwarddiagonal" => Value::Long(22),
        "msopatternsmallgrid" => Value::Long(23),
        "msopatterndotteddiamond" => Value::Long(24),
        "msopatternwidedownwarddiagonal" => Value::Long(25),
        "msopatternwideupwarddiagonal" => Value::Long(26),
        "msopatterndashedupwarddiagonal" => Value::Long(27),
        "msopatterndasheddownwarddiagonal" => Value::Long(28),
        "msopatternnarrowvertical" => Value::Long(29),
        "msopatternnarrowhorizontal" => Value::Long(30),
        "msopatterndashedvertical" => Value::Long(31),
        "msopatterndashedhorizontal" => Value::Long(32),
        "msopatternlargeconfetti" => Value::Long(33),
        "msopatternlargegrid" => Value::Long(34),
        "msopatternhorizontalbrick" => Value::Long(35),
        "msopatternlargecheckerboard" => Value::Long(36),
        "msopatternsmallconfetti" => Value::Long(37),
        "msopatternzigzag" => Value::Long(38),
        "msopatternsoliddiamond" => Value::Long(39),
        "msopatterndiagonalbrick" => Value::Long(40),
        "msopatternoutlineddiamond" => Value::Long(41),
        "msopatternplaid" => Value::Long(42),
        "msopatternsphere" => Value::Long(43),
        "msopatternweave" => Value::Long(44),
        "msopatterndottedgrid" => Value::Long(45),
        "msopatterndivot" => Value::Long(46),
        "msopatternshingle" => Value::Long(47),
        "msopatternwave" => Value::Long(48),
        "msopatternhorizontal" => Value::Long(49),
        "msopatternvertical" => Value::Long(50),
        "msopatterncross" => Value::Long(51),
        "msopatterndownwarddiagonal" => Value::Long(52),
        "msopatternupwarddiagonal" => Value::Long(53),
        "msopatterndiagonalcross" => Value::Long(54),
        "msopicture" => Value::Long(13),
        _ => return None,
    })
}
