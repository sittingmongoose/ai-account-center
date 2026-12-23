from studio import Song,midi
import numpy as np

head="""
G4! Bb4 C52~: Bb4? G4+ Eb42* |
- D4? G4+ Bb42!: A4? G4 E4~ |
F42: Ab4? C5+ Eb53! D5? |
C52: Bb42* - F4? G4 Ab4+ |
Bb43! G4? D5: C5 Bb4? G4+ |
Eb52!: D5? C52~ A4 G4? F4 |
Ab42+ C5: Bb4 D52* F4? G4? |
Eb45> - D4? F4
"""

answer="""
G4! Bb4 C52~: Bb4? G4+ Eb42* |
- D4? G4 Bb42! D5 C5 E5 |
F53! Eb5 C52 Ab4 F4 |
D42 F4 Ab42~ G4 F4 D4 |
G42! Bb4 D52 F5 Eb5 D5 |
C53~ Eb5 Bb4 Ab4 G4 F4 |
- F4 Ab4 C5 Bb42! D42~ |
Eb46> -2
"""

turn=[
('Eb2 Bb2','G3 C4 F4 Bb4'),
('G2 C3','Bb3 D4 F4 A4','Bb3 Db4 E4 G4'),
('F2 C3','Ab3 C4 Eb4 G4'),
('Bb2 F2','Ab3 C4 D4 G4'),
('Eb2 D2','G3 Bb3 D4 F4','F3 A3 Bb3 D4'),
('C2 F2','Eb3 Bb3 D4 G4','A3 C4 Eb4 G4'),
('F2 Bb2','Ab3 C4 Eb4 G4','Ab3 C4 D4 F4'),
('Eb2 Bb2','G3 C4 F4 Bb4','Ab3 B3 D4 F4')]
second=turn[:4]+[
('G2 Bb2','G3 Bb3 D4 F4'),
('Ab2 Ab2','G3 C4 Eb4 Ab4','Gb3 Cb4 Eb4 Ab4'),
('F2 Bb2','Ab3 C4 Eb4 G4','Ab3 C4 D4 G4'),
('Eb2 Bb2','G3 Bb3 C4 Eb4','G3 Bb3 Db4 F4')]

def band(s,b,rows,walk=False,force=1,kit=True,keys='soft'):
    for i,(bass,*voicings) in enumerate(rows):
        bar=b+i
        tones=bass.split()
        nextroot=midi(rows[(i+1)%len(rows)][0].split()[0])
        if walk and rows is second:
            line=[
                'Eb2 F2 G2 F#2','G2 B2 C3 E2','F2 Ab2 C3 B2','Bb2 Ab2 F2 F#2',
                'G2 Bb2 D3 A2','Ab2 C3 Cb3 Ab2','F2 A2 Bb2 D2','Eb2 G2 Bb2 A2'][i].split()
        elif walk and len(tones)==2:
            a,c=map(midi,tones)
            line=[a,a+3 if c>a else a-2,c,nextroot-1 if c<nextroot else nextroot+1]
            if c-a==7:line[1]=a+4 if i in [0,3,4,7] else a+3
            if c==a:line[1]=c+7
            if line[1]==c:line[1]=a+5
        else:line=tones
        for j,n in enumerate(line):
            inst='bass2' if (bar*5+j)%7 in [1,3] else 'bass'
            s.put(bar,j*4/len(line),inst,n,(.88 if len(line)==4 else 1.37),force*(.84 if j%2==0 else .73),lag=-.009)
        if len(line)==2 and i%4 in [1,3]:
            s.put(bar,3.5,'bass',nextroot-1,.35,.57*force)
        patterns=[
            [(0,.88),(1.5,.36),(3,.58)],
            [(.5,.41),(2,.72),(3.5,.36)],
            [(0,.48),(1.5,1.15),(3.5,.32)],
            [(1,.66),(2.5,.49)],
            [(0,1.05),(2,.46),(3.5,.32)],
            [(.5,.46),(1.5,.33),(2,.88)],
            [(0,.55),(2,.61),(3,.42)],
            [(0,1.41),(2.5,.47),(3.5,.29)]]
        for j,(t,d) in enumerate(patterns[i%8]):
            chord=voicings[-1 if t>=2 else 0]
            g=(.295 if not j else .211)*force
            s.chord(bar,t,keys,chord,d,g,strum=s.rng.uniform(.004,.012),lag=.015)
        if not kit:continue
        for j in range(4):
            if j%2==1:
                s.put(bar,j,'hat',s.rng.uniform(57,60),.21,.062*force,lag=-.014)
                s.put(bar,j,'swish',58+(i+j)%6,.45,s.rng.uniform(.188,.265)*force,-.19,lag=.014)
            if j%2==0:
                s.put(bar,j,'kick',62,.33,.248*force,wet=.55)
                s.put(bar,j+.12,'broom',58+(i+j)%6,.74,.078*force,-.08)
            if i%8!=7 or j<2:
                s.put(bar,j,'ride' if j!=1 else 'ride2',s.rng.uniform(58,60),.82,(.037 if j%2 else .029)*force)
            if j%2 and not (i%4==3 and j==3):
                s.put(bar,j+.5,'ride',61,.44,.019*force,lag=-.01)
        if i%2==1:
            s.put(bar,.5,'swish',61,.3,.107*force,-.19,lag=.024)
        if i%4==3:
            for j,t in enumerate([2.5,3,3.5]):
                s.put(bar,t,'swish',58+j,.33,[.112,.125,.16][j]*force,-.12)
        if i in [0,4]:
            s.put(bar,0,'splash',56,2.6,.065*force)

def skyline():
    s=Song('skyline','Last Train in the Rain',[113,115,116,115,116,117,116,112,116,118,118,116,117,116,114,112,
        111,112,114,112,113,114,115,112,
        118,119,120,118,118,116,116,110,
        108,110,111,111,112,113,114,112,
        116,118,118,117,118,119,117,113,
        114,114,116,116,113,111,106,109],swing=.613,room=(.017,1.11),wet=1.06)
    pace=[.916,.921,.943,.954,.922,.965,.938]
    s.tempi=[round(tempo*pace[bar//8],2) for bar,tempo in enumerate(s.tempi)]
    s.at=np.cumsum([0]+[60*s.meter/n for n in s.tempi])
    band(s,0,turn)
    band(s,8,second,True)
    s.line(0,'soft',head,1.034,-.04,gate=.961,lag=.018)
    s.line(0,'vibes',"""
    G42 C53> -3 | -2 G4 Bb42* -3 |
    F42 -2 Eb53 - | C52 Bb42* -4 |
    Bb43 G4 -4 | Eb53 -5 |
    -4 D52* -2 | Eb44> -4
    """,.216,.33,gate=.83,wet=1.65)
    s.line(0,'muted',"""
    -3 Bb43> -2 | -4 - Bb4 G4 E4 |
    F44> -4 | -4 D43* - |
    -4 F43~ G4 | Bb43 G4 Eb42* -2 |
    -4 Bb43 C5 | G44> -4
    """,.233,.22,gate=.923,wet=1.83)
    s.line(0,'grand',"""
    G32 Bb32 -4 | -8 | Ab34 -4 | F34 -4 |
    G34 -4 | -4 A32* -2 | Ab32* -2 F32* -2 | G34 -4
    """,.238,-.36)

    s.line(0,'reed',"""
    -5 Eb4 F4 G4 | Bb42* -6 |
    -5 F4 G4 Ab4 | Bb43* F4 D42* -2 |
    -4 G42 F42 | Eb43~ C4 D42* -2 |
    -6 G4 F4 | Eb42 - Bb3 C4 D4 Eb4 F4
    """,.41,.23)
    s.line(0,'viola',"""
    Bb36> -2 | G34~ E34< |
    Ab36 G42 | F44 D44 |
    G34~ F34 | Eb34~ A34 |
    C44~ D44 | G36> -2
    """,.17,.32,gate=.99,wet=1.52)
    s.line(0,'violin',"""
    -8 | -4 Bb44< |
    C55> Ab43 | G44~ F44 |
    D54~ D54 | Bb44~ C54 |
    Ab44~ F44 | Eb46> -2
    """,.126,-.49,gate=1,wet=1.54)
    s.line(8,'reed',answer,.95,.055,gate=.965)
    s.line(8,'soft',"""
    -5 D5 Eb5 F5 | G52* -5 Bb4 |
    Ab42* -4 G4 Ab4 | Bb43* C5 D52* -2 |
    -5 G4 A4 Bb4 | Eb52* -4 Cb5 Ab4 |
    -5 Ab4 G4 F4 | Eb42 G4 Bb4 C5 Eb5 F52
    """,.63,-.24)
    for j,row in enumerate(second):
        if j in (0,2,3,5,6):
            notes=row[1].split()
            for t in [1,3] if j%2==0 else [1.5,3]:
                s.chord(8+j,t,'pluck',notes[1:],.32,.15,-.42)
    s.line(8,'cello',"""
    -8 | -4 G34< | Ab34 C44 | Bb36~ Ab32 | G34~ F34 | Eb36> F32 |
    G32 Ab32~ F34 | Eb36> -2
    """,.239,.39,gate=1.01,wet=1.43)
    for j in range(4,8):
        for k,v in enumerate(second[j][1:]):
            s.chord(8+j,k*2,'violin',v.split()[1:3],1.92 if len(second[j])==3 else 3.95,.192,-.46,wet=1.5)
    bridge=[
        ('Ab2 Eb2','G3 C4 Eb4 Bb4'),
        ('Db2 Ab2','F3 Cb4 Eb4 G4'),
        ('G2 Bb2','F3 G3 Bb3 D4'),
        ('C2 E2','G3 Bb3 Db4 E4'),
        ('F2 C3','Ab3 C4 Eb4 G4'),
        ('G2 B2','F3 Ab3 B3 D4'),
        ('C3 F2','G3 Bb3 D4 Eb4','A3 C4 Eb4 G4'),
        ('F2 Bb2','Ab3 C4 Eb4 G4','Ab3 C4 D4 G4')]
    band(s,16,bridge,False,.97)
    s.line(16,'sax',"""
    C43: Eb4 G43~ F4 | Eb44> - Cb4 Ab3 G3 |
    Bb33 D4 F42 G4 Bb4 | A43~ G4 E42* -2 |
    - C4 F4 G4 Ab43! C5 | B43: Ab4 G42 D4 B3 |
    C43 Eb4 A42 G4 Eb4 | F44> - D4 F4 Ab4
    """,.76,.05,gate=.99,lag=.014)
    s.line(16,'violin',"""
    Eb54~ C54 | Cb54~ Ab44 |
    Bb48< | Db54~ C54 |
    C54~ Eb54 | D58< |
    Eb54~ C54 | Ab44~ Bb44
    """,.205,-.48,gate=1.01,wet=1.36)
    s.line(16,'viola',"""
    G44 F44 | F44 Eb44 |
    D48< | E44~ G44 |
    Ab44~ G44 | F44~ D44 |
    C44~ Eb44 | F46> -2
    """,.159,.4,gate=1)
    s.line(16,'soft',"""
    -6 C5? Bb4 | Ab42 Cb5 Eb5 F52* -2 |
    -6 G4? Bb4 | Db52* -2 - G4 Bb4 C5 |
    Eb52* -6 | -4 F5 D5 B4 Ab4 |
    G42* -6 | C52~ D5 Eb5 F52* -2
    """,.54,-.26)
    s.line(20,'flute',"""
    -4 C53~ Eb5 | D54> -2 B4 D5 |
    Eb55 C5 A4 G4 | Ab42~ C52~ Bb43> -
    """,.22,.26,wet=1.3)
    shout=[
        turn[0],
        ('A2 D2','G3 C4 Eb4 A4','F#3 C4 Eb4 A4'),
        ('G2 D3','F3 Bb3 D4 A4'),
        ('C3 E2','E3 Bb3 D4 G4'),
        turn[2],
        ('Ab2 Db2','Gb3 Cb4 Eb4 F4','F3 Ab3 Cb4 Eb4'),
        ('Bb2 C3','G3 Bb3 D4 F4','G3 Bb3 Db4 E4'),
        turn[6]]
    band(s,24,shout,True,1.08,True,'grand')
    s.line(24,'muted',"""
    Bb42! - Eb52* G5 F5 Eb5 | C53~ A4 F#42* D4? F#4 |
    G44> -2 Bb4 D5 | G53! E5 C52* -2 |
    -4 Ab42! C5 Eb5 | F52 Eb52* -2 Cb5 Ab4 |
    Bb42 G4 D5 C53> Bb4 | Ab42* - C5 D52* -2
    """,.463,.12,gate=.965,wet=1.64)
    s.line(24,'sax',"""
    G42! - Bb42* D5 C5 Bb4 | A43~ Eb4 D42* A3? D4 |
    D44> -2 G4 Bb4 | E53! C5 G42* -2 |
    -4 F42! Ab4 C5 | Cb52 Ab42* -2 Ab4 F4 |
    G42 Eb4 Bb4 G43> E4 | F42* - Ab4 Bb42* -2
    """,.418,-.12,gate=.917,wet=1.23)
    s.line(24,'reed',"""
    -8 | -6 D5 Eb5 |
    F52! D5 Bb4 G42* -2 | -5 Bb4 A4 G4 |
    C53~ Ab4 F42* -2 | -4 Ab4 F4 Eb42* |
    -8 | -5 Bb4 Ab4 F4
    """,.597,.34)
    s.line(24,'soft',"""
    -6 G4 Eb4 | -4 A4 C5 Eb5 D5 |
    Bb42* -6 | -4 E4 G4 Bb4 C5 |
    Ab43? -5 | -3 F4 Cb4 Ab3 F32 |
    G32* -3 E4 G4 Bb4 | C52* -2 D52* -2
    """,.677,-.41)
    for j in range(8):
        if j in (1,3,5,7):
            for at in [0,1.5,2.5]:
                voices=shout[j][-1 if at>=2 else 1].split()
                s.chord(24+j,at,'spic',voices[1:],.38,.177,-.52)
                s.put(24+j,at,'cspic',voices[0],.5,.232,.22)
    quiet=[
        turn[0],('B2 G2','G3 B3 D4 F4'),('C3 G2','G3 Bb3 D4 Eb4'),
        ('Bb2 Eb2','Ab3 C4 D4 F4','G3 Bb3 Db4 F4'),bridge[0],
        ('A2 Eb2','Gb3 A3 C4 Eb4'),shout[6],turn[6]]
    band(s,32,quiet[:4],False,.71,False)
    band(s,36,quiet[4:],False,.91)
    s.line(32,'vibes',"""
    Eb42* - G4 Bb42* G4 Eb4 | D43 F4 Ab42* B3 D4 |
    G44> -4 | -3 F4 Bb42* -2 |
    C53~ Bb4 Ab42 G4 Eb4 | Gb42 Eb4 C4 A32* -2 |
    -3 Bb4 G42* E4 G4 | Ab44> -4
    """,.438,.18,wet=1.45)
    s.line(32,'grand',"""
    -4 G42* Bb4 Eb5 | F52* D52* -4 |
    - G3 C4 Eb4 G43: F4 | D42 Bb3 D4 Db43~ C4 |
    -2 Eb4 G4 C52* -2 | -3 A4 Gb5 Eb5 C5 A4 |
    G42! F4 Eb4 Db53~ C5 | Ab4 F4 C4 Eb4 D42 F4 Ab4
    """,.854,-.11,gate=.942)
    s.line(36,'violin',"""
    Eb53~ C5 Bb44 | C54~ A44 |
    G44~ E44 | F44~ D44
    """,.208,-.5,gate=1,wet=1.42)
    s.line(36,'cello',"""
    C44~ Ab34 | A34~ Gb34 | Eb34~ E34 | F34~ Bb34
    """,.19,.42,gate=1)
    band(s,40,second,True,1.06)
    s.line(40,'reed',answer,.735,.14,gate=.966)
    s.line(40,'violin',answer,.431,-.33,gate=1.036,lag=-.018,wet=1.39)
    s.line(40,'grand',"""
    G3 Bb3 C42~ Bb3 G3 Eb42* | - D4? G4 Bb42! D5? C5? E5? |
    F52* -6 | -4 - Ab4 Bb4 D5 |
    G42* -5 F4 | Eb52* -3 Cb5 Ab4 F4 |
    Ab42* -2 Bb42* -2 | Eb43> -5
    """,.397,-.22,gate=.81)
    s.line(40,'flair',"""
    -4 Eb52~ G52 | D54~ E54 |
    F52! C5 Ab4 Eb54 | F54> -4 |
    D54~ Bb44 | C54~ Eb54 |
    F52 Eb5 C5 D54 | Eb56> -2
    """,.263,-.04,gate=.994,wet=1.53)
    s.line(40,'horn',"""
    Eb44~ G44 | D44~ C44 |
    F44~ Ab44 | Bb44~ F44 |
    G44~ Bb44 | Ab46 Gb42 |
    F44~ D44 | G46> -2
    """,.198,.37,gate=1)
    s.line(40,'cello',"""
    Bb36> G32 | Bb34~ G34 |
    Ab36 C42 | D44~ Bb34 |
    Eb44~ D44 | C44~ Cb44 |
    Ab34~ Bb34 | Eb36> -2
    """,.241,.43,gate=1)
    for j in range(8):
        for t in ([.5,1.5,3] if j%2==0 else [1,3.5]):
            s.chord(40+j,t,'pluck',second[j][-1 if t>=2 else 1].split()[1:3],.31,.167,-.57)
    tag=[bridge[0],bridge[1],bridge[2],bridge[3],turn[2],turn[3],turn[0],turn[7]]
    band(s,48,tag[:6],False,.94)
    s.line(48,'soft',"""
    C54> - Eb5 F5 G5 | Ab53: F5 Eb52* Cb5 Ab4 |
    Bb43~ D5 G52 F5 D5 | E53: D5 C52* -2 |
    Ab4 C5 Eb52~ C5 Ab4 F42 | G42* - F4 D5 C5 Bb4 Ab4 |
    G42! Eb42* C42* -2 | Eb45> -3
    """,.903,-.18)
    s.line(48,'reed',"""
    Eb43~ G4 Bb42* -2 | -4 Cb52 Ab4 F4 |
    G44> -4 | -4 G42 Bb4 G4 |
    C54~ Ab44 | D54~ Bb44 |
    G42* - C52* -3 | Bb43> -2 D4? Eb4 F4
    """,.57,.16,gate=.951)
    s.line(48,'sax',"""
    Ab43~ C5 Eb52* -2 | -4 Ab42 F4 Eb4 |
    D44> -4 | -4 E42 G4 E4 |
    Ab44~ F44 | Bb44~ F44 |
    Eb42* - G42* -3 | G43> -5
    """,.392,.34)
    s.line(48,'violin',"""
    C58< | Cb58< | Bb48< | Bb44~ G44 |
    Ab44~ C54 | D54~ F54 | Eb55> -3 | -8
    """,.191,-.41,gate=1.01)
    for at in [0,1.5]:
        s.put(54,at,'bass','Eb2' if not at else 'Bb2',1.15,.8)
        s.chord(54,at,'pluck','G3 C4 F4 Bb4',.58,.205,-.51)
        s.put(54,at,'swish',61,.42,.18)
    s.put(55,0,'bass','Eb2',1.99,.715)
    s.chord(55,0,'soft','Bb3 C4 G4 Bb4',1.73,.268)
    s.put(55,2.5,'bass','Bb1',.88,.579)
    s.chord(55,2.5,'soft','Ab3 C4 D4 F4',.81,.211)
    s.put(55,3,'broom',59,.91,.17)
    for event in s.events:
        if event.instrument=='soft' and event.force<.48:
            event.force*=.863
            event.hold*=1.14
        if event.instrument in ('reed','sax','muted'):
            event.start+=.018
        if event.instrument in ('viola','violin','cello'):
            event.wet*=1.22
            event.force*=.93
        if event.instrument in ('bass','bass2'):
            event.hold*=1.089
        if event.instrument=='kick':
            event.force*=.837
    return s

if __name__=='__main__':skyline().render()
