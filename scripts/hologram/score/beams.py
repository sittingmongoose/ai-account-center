from studio import Song
from orchestra import harmony,strings,cascade,hits,ostinato

pier=harmony("""
C2 G2 E3 G3 C4 | G2 C3 G3 C4 E4 | G2 D3 F3 B3 D4 | C2 G2 E3 G3 C4 |
F2 C3 A3 C4 F4 | E2 G2 G3 C4 E4 | D2 A2 F3 A3 D4 | G2 D3 F3 B3 D4
""")
slip=pier[:4]+harmony("""
F2 C3 A3 C4 F4 | E2 G2 G3 C4 E4 | G2 D3 F3 B3 D4 | C2 G2 E3 G3 C4
""")
crew=harmony("""
F2 C3 A3 C4 F4 | A2 C3 A3 C4 E4 | G2 D3 G3 B3 D4 | C2 G2 E3 G3 C4 |
D2 A2 F3 A3 D4 | E2 G2 G3 C4 E4 | F2 C3 A3 C4 D4 | G2 D3 F3 B3 D4
""")
ship=harmony("""
G2 D3 G3 B3 D4 | F#2 D3 A3 C4 D4 | E2 B2 G3 B3 E4 | D2 A2 F#3 A3 D4 |
C2 G2 G3 C4 E4 | B1 G2 G3 B3 D4 | A2 E3 G3 A3 C4 | D2 A2 F#3 C4 D4
""")
dawn=harmony("""
A2 E3 G3 C4 E4 | E2 B2 G3 B3 E4 | F2 C3 A3 C4 E4 | C2 G2 G3 C4 E4 |
D2 A2 F3 A3 D4 | A2 E3 E3 A3 C4 | F2 C3 A3 C4 F4 | G2 D3 F3 B3 D4
""")
march="""
G32!* E3 G3 | C43~ E4 | D4* B3* G32 | E33 - |
F3 A3 C42! | G32 E3 C3 | D32* F3 A3 | G33> -
"""
wake="""
G32!* E3 G3 | C43~ E4 | D4* B3* G32 | E32 - G3 |
A32 C4 F4 | E42 D4 C4 | B3* G3* D42 | C43> -
"""
rope="""
A32! A3 C4 | E43~ C4 | B3 D4 G42 | E43> - |
D42* D4 F4 | E42 C4 G3 | A32 C4 F4 | D43> -
"""
mast="""
D42! G42 | F#43 D4 | E4* G4* B42 | A42 D42 |
E43 D4 | B32 G32 | A3 C4 E42 | D43> -
"""
glow="""
C43 E4 | B33 G3 | A32 C42 | G34> |
F32 A3 D4 | C42 A32 | F42 E4 C4 | D44>
"""

def shift(s,start,chords,mood,g):
    for j,ch in enumerate(chords):
        k=start+j
        lo=ch[0]
        hi=ch[2:]
        brass=mood in ('brass','full')
        light=mood in ('work','brass','full','sail')
        s.put(k,0,'bass',lo,1.129,.866*g,.062)
        if mood=='dawn':
            s.put(k,0,'low',lo+12,1.612,.389*g,.17)
            s.chord(k,1,'soft',hi,.934,.248*g,-.356,strum=.028)
            cascade(s,k,.08,'harp',ch[1:],.46,.248*g,.358)
            continue
        s.put(k,0,'cspic',lo+12,.422,.309*g,.322)
        s.chord(k,1,'pluck',[n+12 for n in hi],.391,.178*g,-.39,strum=.008)
        if j%4 in (0,2):
            s.put(k,1.5,'low',ch[1]+12,.357,.303*g,.35)
        if j%4==3:
            s.put(k,1.5,'bass',ch[1],.381,.516*g,.043)
        if light:
            hits(s,k,'kick','8--3' if j%2 else '8---',61,.41*g)
            hits(s,k,'tap','--5-' if j%4!=3 else '-463',[57,64,60,62],.15*g,-.241)
            hits(s,k,'swish','4-53' if j%2 else '4-63',[61,60,59,62],.143*g,.384)
            if mood!='work':
                hits(s,k,'clap','--4-' if j%4!=3 else '--53',58,.104*g,-.109)
            if j%2==1:
                hits(s,k,'snare','----5--2' if j%4==1 else '----5-34',[64,66],.203*g,.13,.25,.165)
        if brass:
            s.chord(k,1,'hs',hi[1:],.459,.172*g,.324,strum=.006)
            if j%2==0:
                s.put(k,0,'earth',56,.926,.291*g,.037)
                s.put(k,1.5,'spic',hi[-1]+12,.349,.151*g,-.52)
            if j==0:s.put(k,0,'splash',57,1.783,.079*g,-.527)
        if mood=='sail':
            s.put(k,0,'soft',ch[1],.896,.308*g,-.199)
            s.chord(k,1,'grand',hi,.621,.209*g,-.163,strum=.016)
        if mood=='tips':
            s.put(k,1,'wood',51,.389,.083*g,.462)
            s.put(k,1.5,'wood',56,.239,.054*g,.362)

def beams():
    tempi=[
        84,87,89,87,88,87,86,84,89,91,92,90,91,93,90,85,
        91,92,94,91,92,94,91,89,94,93,96,95,92,91,89,85,
        92,94,97,95,96,96,92,89,86,85,86,83,87,88,84,80,
        85,86,89,86,89,91,87,83,89,92,93,91,92,94,90,87,
        92,94,96,94,96,95,93,88,94,96,98,95,96,93,91,84,
        88,89,91,88,90,87,82,78]
    s=Song('beams','The Little Tug Takes Charge',tempi,2,.592,seed=147,room=(.026,1.291),wet=1.174)
    shift(s,0,pier,'tips',.989)
    s.line(0,'bassoon',march,.758,-.078,gate=.872)
    s.line(0,'low',march,.298,.224,gate=.779)
    s.line(0,'pip',"""
    -4 | E52* -2 | -4 | G42 C5* E5* |
    A42* -2 | -4 | A42 D52 | B42* G4* B4*
    """,.327,.344,gate=.682)
    hits(s,5,'brush','--6-',62,.176)
    hits(s,7,'snare','----4-25',[63,66,62],.191,.12,.25,.219)
    shift(s,8,slip,'work',1)
    s.line(8,'reed',wake,.601,.059,offset=12,gate=.941)
    s.line(8,'bassoon',"""
    C32* E32* | G32* C42* | B32 G32 | C32* E3 G3 |
    F32 A32 | G32 E32 | D33 G3 | C33> -
    """,.392,-.272,gate=.762)
    s.line(8,'spic',wake,.202,-.479,offset=12,gate=.604)
    s.line(8,'accordion',"""
    -4 | -2 E42 | D42* B32 | G33> - |
    C42 F42 | E42 C42 | D42 G42 | E43> -
    """,.184,.338,gate=.857)
    shift(s,16,crew,'sail',1.012)
    s.line(16,'accordion',rope,.296,.049,offset=12,gate=.898)
    s.line(16,'reed',rope,.429,-.136,gate=.958)
    s.line(16,'bassoon',"""
    F32 A32 | C42 A32 | G32 B32 | C42* G32* |
    F32 D32 | G32 E32 | A32 F32 | G33> -
    """,.343,.29,gate=.761)
    s.line(16,'pip',"""
    -4 | -2 C52* | B42* D52* | E53> - |
    -4 | -4 | F42* A42* | G42* G4* A4*
    """,.252,-.414)
    strings(s,20,crew[4:],.153,False)
    shift(s,24,pier,'brass',1.037)
    s.line(24,'trumpet',march,.419,.146,offset=12,gate=.954)
    s.line(24,'bassoon',march,.474,-.11,gate=.881)
    s.line(24,'flute',"""
    E42! C52 | E53> - | B42 D52 | C52* -2 |
    C53 A4 | E42 G42 | A42 C52 | B43> -
    """,.309,-.356,gate=.962)
    strings(s,24,pier,.149,False)
    shift(s,32,ship,'brass',1.068)
    s.line(32,'horn',mast,.482,.032,gate=.975)
    s.line(32,'reed',mast,.421,-.21,gate=.901)
    s.line(32,'flair',"""
    -2 B42 | D53> - | E53 D5 | F#52* -2 |
    E52 G52 | D52 B42 | C53 A4 | F#44>
    """,.336,-.361,gate=.966)
    s.line(32,'hs',"""
    G32 D32 | F#32 A32 | B32 G32 | D32 A32 |
    E32 C32 | D32 G32 | A32 E32 | D32* -2
    """,.277,.371,gate=.66)
    s.line(36,'violin',"""
    G43 A4 | B42 D52 | C53 E5 | F#54>
    """,.256,-.477,gate=1.016)
    hits(s,39,'snare','3-4-5-45',[63,65],.213,.169,.25,.212)
    shift(s,40,dawn,'dawn',.971)
    s.line(40,'violin',glow,.483,-.228,offset=12,gate=1.04)
    s.line(40,'reed',glow,.421,.113,offset=12,gate=.973)
    s.line(40,'cello',"""
    A34 | B32 G32 | C44 | E32 G32 |
    A34 | E32 C32 | F32 C32 | B24>
    """,.312,.371,gate=1.044)
    strings(s,40,dawn,.161,False,True)
    shift(s,48,crew,'dawn',.928)
    s.line(48,'flair',rope,.468,-.039,offset=12,gate=.986,wet=1.444)
    s.line(48,'soft',rope,.498,.143,offset=12,gate=.948)
    s.line(48,'horn',"""
    F34 | E32 A32 | D42 B32 | G34 |
    F33 A3 | C42 B32 | A32 F32 | G34>
    """,.309,.328,gate=.951)
    strings(s,48,crew,.181,False)
    cascade(s,55,0,'harp','G2 D3 G3 B3 D4 F4 G4 B4 D5',.208,.376,-.54)
    hits(s,55,'snare','----3-45',[65,63],.166,.142,.25,.198)
    shift(s,56,pier,'tips',.932)
    s.line(56,'bassoon',march,.653,-.077,gate=.814)
    s.line(56,'pip',"""
    E42* G42* | -2 C52* | B4* D5* B42* | G43> - |
    C52* F52* | E52* C52* | F42* A42* | D53> -
    """,.384,.312,gate=.671)
    s.line(56,'pluck',march,.283,-.452,offset=12,gate=.734)
    for i in range(60,64):
        hits(s,i,'brush','--5-',62,.226,-.121)
        hits(s,i,'kick','7---',59,.307)
    hits(s,63,'snare','---34567',[62,65],.223,.124,.25,.231)
    shift(s,64,slip,'full',1.057)
    s.line(64,'trumpet',wake,.407,.074,offset=12,gate=.969)
    s.line(64,'oboe',wake,.318,-.167,offset=12,gate=.933)
    s.line(64,'horn',"""
    C43 G3 | E42 C42 | D42 G32 | G32* E32* |
    F32 A32 | G32 C42 | D43 B3 | C44>
    """,.371,.379,gate=.953)
    s.line(64,'violin',"""
    C52 G42 | E52 C52 | D53 B4 | C52 -2 |
    C52 A42 | G43 C5 | D52 B42 | E53> -
    """,.287,-.43,gate=.963)
    strings(s,64,slip,.163,False)
    shift(s,72,crew,'sail',1.058)
    s.line(72,'violin',rope,.516,-.167,offset=12,gate=1.023)
    s.line(72,'accordion',rope,.259,.193,offset=12,gate=.928)
    s.line(72,'bassoon',"""
    C42 A32 | E32 A32 | G33 B3 | C43 G3 |
    D32 D42 | E32 G32 | A32 F32 | B32 G32
    """,.427,.391,gate=.817)
    strings(s,72,crew,.173,False)
    s.put(72,0,'splash',56,2.13,.094,-.354)
    shift(s,80,slip,'tips',.896)
    s.line(80,'reed',wake,.529,.092,offset=12,gate=.899)
    s.line(80,'bassoon',wake,.515,-.207,gate=.769)
    s.line(80,'low',wake,.289,.307,gate=.781)
    s.line(84,'pip',"""
    F52* -2 | G42* E52* | B42* G42* | E52* -2
    """,.269,.384)
    s.chord(87,0,'grand','C3 G3 E4 G4 C5',.811,.27,.163,strum=.008)
    s.put(87,1.502,'bassoon','G2',.32,.398,-.217)
    return s

if __name__=='__main__':beams().render()
