from studio import Song
from orchestra import harmony,strings,hits,cascade,ostinato

bay=harmony("""
Bb2 F3 Bb3 D4 F4 | Ab2 Eb3 Ab3 C4 Eb4 | Eb2 Bb2 G3 Bb3 Eb4 | F2 C3 A3 C4 F4 |
G2 D3 G3 Bb3 D4 | D2 A2 F3 A3 D4 | Eb2 Bb2 G3 Bb3 D4 | F2 C3 Bb3 C4 F4
""")
reef=harmony("""
Bb2 F3 Bb3 D4 F4 | D2 A2 F3 Bb3 D4 | Eb2 Bb2 G3 Bb3 Eb4 | F2 C3 A3 C4 F4 |
G2 D3 G3 Bb3 D4 | Eb2 Bb2 G3 Bb3 Eb4 | F2 C3 A3 C4 Eb4 | Bb2 F3 Bb3 D4 F4
""")
summit=harmony("""
G2 D3 G3 Bb3 D4 | Eb2 Bb2 G3 Bb3 Eb4 | Bb2 F3 Bb3 D4 F4 | F2 C3 A3 C4 F4 |
C2 G2 G3 C4 Eb4 | G2 D3 G3 Bb3 D4 | Ab2 Eb3 Ab3 C4 Eb4 | F2 C3 A3 C4 F4
""")
lagoon=harmony("""
Eb2 Bb2 G3 Bb3 D4 | F2 C3 A3 C4 F4 | D2 A2 F3 A3 D4 | G2 D3 G3 Bb3 D4 |
C2 G2 Eb3 G3 C4 | D2 Bb2 F3 Bb3 D4 | Eb2 Bb2 G3 Bb3 Eb4 | F2 C3 A3 C4 F4
""")
blaze="""
Bb43! F42 Bb4 D54~ C5 Bb4 | Eb53 C53 Ab43~ -3 | G42 Bb4 Eb53 D52 C5 Bb43 | A45> - F42 G4 A43 |
Bb43! D52 F5 G53~ F52 D5 | A43 D53 F54> -2 | G43 Bb42 D5 Eb53 G53 | F56> -3 C5 Bb4 A4
"""
dance="""
Bb42 D5 F53~ -2 D5 Bb42 C5 | D53 A42 F4 Bb43~ -3 | G43 Bb42 C5 Eb53~ D52 C5 | A45> - C53 F43 |
Bb42 D5 G53~ F52 D5 C52 Bb4 | G43 Eb52 D5 Bb43~ G43 | A42 C5 F53 Eb52 C5 A43 | Bb46> -6
"""
peak="""
D53! G55~ F5 D52 Bb4 | Eb55 D5 C53 Bb43 | D53 F52 G5 Bb54~ A5 G5 | F56> C53~ A43 |
G43! C55~ Eb5 G53 | D55 C5 Bb43 G43 | Ab43 C53 Eb53 Ab53 | F56> -6
"""
blue="""
G45 Bb4 D53~ Bb43 | A44~ F42 C53 D5 Eb52 | F53 D55~ C5 A43 | Bb46> -3 G4 A4 Bb4 |
C54 Eb52 G53 Eb52 C5 | D55~ C5 Bb43 G43 | G43 Bb43 Eb53 G53 | F55 Eb5 D53 C53
"""
third=1/3

def play(s,k,part,phrase,volume,pan,gate=.945,offset=0,wet=1):
    s.line(k,part,phrase,volume,pan,gate=gate,offset=offset,unit=third,wet=wet)

def pulse(s,k,chords,strength,part):
    for i,ch in enumerate(chords):
        b=k+i
        full=part in ('climb','final','brass')
        wet=part=='cove'
        top=ch[2:]
        drive=strength*(.813 if wet else 1)
        fifth=ch[1]-12 if ch[1]>44 else ch[1]
        if fifth<30:fifth+=12
        s.put(b,0,'bass2',ch[0],1.42,.928*drive)
        s.put(b,2,'bass',fifth,.823,.657*drive)
        if not wet:
            s.put(b,11*third,'bass2',fifth,.304,.487*drive)
            s.put(b,5*third,'low',ch[1]+12,.327,.39*drive,.351)
        q=[ch[1]+12,*top,top[0]+12,top[1]+12,top[2]+12]
        pattern='14-3-25-32-4' if i%2 else '13-4-23-52-3'
        if wet:pattern='1--4-23----4'
        if part=='climb':pattern='1324-25-432-'
        ostinato(s,b,'marimba',q,pattern,.419*drive,-.426,third,.574)
        if i%2==0 and not wet:
            ostinato(s,b,'marimba',q,'--3--5-6-4--',.314*drive,.487,third,.67)
        if wet:
            cascade(s,b,.996,'harp',q[1:6],.332,.267*drive,.37,1.253)
            hits(s,b,'bongo','-----4----2-',59,.15*drive,.285,third)
            continue
        def beat(inst,patt,pitch,gain,pan):
            hits(s,b,inst,patt,pitch,gain*drive,pan,third)
        beat('conga','7----56-3--5' if i%2 else '6--3-57----4',[56,65,60],.399,-.262)
        beat('bongo','---4---3-5--' if i%2 else '--3----5-34-',[57,66,64],.342,.423)
        beat('shaker','5-33-26-53-4' if i%2 else '7134-46143-4',[58,61,63],.166,.504)
        beat('earth','7-----5-----' if i%2 else '8----37-----',56,.324,.01)
        if full:
            beat('tom','----23---634' if i%4==3 else '3-------4--2',[54,58,53,62],.34,.235)
            beat('kick','8-----6-----',54,.314,0)
            beat('cabasa','---3-----5--',57,.081,-.453)
            for t in (0,1.667,2,3):
                s.put(b,t,'cspic',ch[1],.389,.327*drive,.3)
            for t in ((5*third,3) if i%2 else (1,8*third)):
                s.chord(b,t,'spic',top,.386,.104*drive,-.519,strum=.003)
            if i%4==0:
                s.put(b,0,'splash',54,2.17,.131*drive,.395)
        else:
            s.chord(b,1,'pluck',top,.471,.088*drive,-.283)
            s.chord(b,8*third,'pluck',top,.432,.102*drive,.313)
        if i%4==3:
            beat('mallet','--------4-36',[61,63,56,51],.267,.109)

def ring():
    tempi=[
        94,97,98,94,95,97,94,91,
        93,96,97,95,98,100,96,90,
        99,101,102,99,100,102,99,94,
        89,90,92,88,91,94,95,92,
        98,100,101,101,103,104,102,97,
        99,101,99,96,97,95,92,87,
        93,96,97,94]
    s=Song('ring','The Island Wakes',tempi,seed=485,room=(.032,1.975),wet=1.32)
    pulse(s,0,bay,1,'brass')
    play(s,0,'trumpet',blaze,.527,-.009,.926,wet=1.392)
    play(s,0,'horn',blaze,.382,.246,.991,-12)
    play(s,0,'ts',"""
    Bb43! -3 D53 -3 | Eb53! -3 C53 -3 | -3 Eb53 -2 C5 Bb43 | A43* -3 -6 |
    Bb43! -3 G53 -3 | -6 F53 -3 | -3 D53 Eb53 G53 | F53! -9
    """,.174,-.254,.476)
    play(s,0,'flute',"""
    -9 F53 | -6 Ab53 G53 | Eb56~ G53 -3 | F55> -7 |
    -6 D53 Bb43 | F54~ D52 A43 F43 | Bb43 G43 C53 Eb53 | C56> -6
    """,.333,-.358,.966)
    play(s,0,'hs',"""
    F43 -3 Bb43 -3 | Eb43 -3 Ab43 -3 | Eb43 -3 Bb43 -3 | C43 -3 F43 -3
    """,.283,.418,.71)
    strings(s,4,bay[4:],[.163,.152,.188,.223],False)
    pulse(s,8,reef,1,'reef')
    play(s,8,'reed',dance,.621,.043,.954)
    play(s,8,'marimba',dance,.389,.293,.722)
    play(s,8,'bassoon',"""
    Bb33 F33 D33 F33 | F33 A33 Bb34 -2 | G33 Eb33 Bb33 G33 | F33 A33 C43 F33 |
    G33 Bb33 D43 G33 | Bb33 G33 Eb33 G33 | A35 F3 C43 Eb43 | D36> F33 Bb33
    """,.274,-.292,.737)
    play(s,8,'flair',"""
    -12 | -6 F53 D53 | Eb55 D5 G53 Eb53 | C55 -7 |
    -6 G53 D53 | Eb56> -6 | -6 A43 C53 | D53 F52 G5 F54> -2
    """,.296,-.411,.966)
    strings(s,12,reef[4:],.173,False)
    pulse(s,16,summit,1.084,'climb')
    play(s,16,'violin',peak,.562,-.214,1.033)
    play(s,16,'horn',peak,.48,.264,.984,-12,1.375)
    play(s,16,'trumpet',"""
    Bb43 D53 D56> | G43 Bb43 Eb55> - | Bb43 D53 F56~ | A43 C53 F55 - |
    Eb43 G43 C53 Eb53 | Bb46~ D56 | C53! Eb53 C53 Ab43 | A45 C5 F53> -3
    """,.344,.087,.962)
    play(s,16,'flair',"""
    -6 Bb53 A53 | G55 F5 Eb53~ D53 | Bb43 D53 F53 Bb53 | A55> -7 |
    -6 G55 Eb5 | D56~ -6 | Ab55 G5 Eb53 C53 | F55> -7
    """,.264,-.391,.942)
    strings(s,16,summit,.181,False)
    s.put(22,0,'gong',55,2.81,.129,-.41)
    hits(s,23,'earth','6-----5--345',[57,51,54],.365,.04,third)
    pulse(s,24,lagoon,.972,'cove')
    play(s,24,'marimba',blue,.702,.064,.971)
    play(s,24,'flair',blue,.517,-.124,.983,wet=1.473)
    play(s,24,'cello',"""
    Eb43~ D43 Bb36 | C46~ A36 | D44 F32 A33 D43 | G36> -6 |
    G36 Eb43 C43 | D45~ Bb3 F33 Bb33 | Eb46~ Bb36 | A36> F36
    """,.361,.359,1.011)
    play(s,24,'reed',"""
    -6 G43 Bb43 | A46> -6 | D53 A43 F43 A43 | G45> -7 |
    -6 Eb53 G53 | F56~ D56 | Bb43 G43 Eb43 Bb43 | A46> -6
    """,.291,-.32)
    strings(s,28,lagoon[4:],[.14,.151,.184,.214],False)
    cascade(s,31,2,'harp','F3 A3 C4 F4 A4 C5 F5 A5',.231,.451,-.421)
    hits(s,31,'conga','-----7-54-56',[56,62,61],.36,-.262,third)
    hits(s,31,'tom','------4-5-67',[61,55,50],.391,.306,third)
    pulse(s,32,bay,1.102,'final')
    play(s,32,'trumpet',blaze,.469,.081,.947)
    play(s,32,'violin',blaze,.483,-.291,1.021)
    play(s,32,'horn',"""
    F43 Bb43 F46 | Ab43 Eb43 Ab46 | Bb43 G43 Eb46 | F46 C46 |
    D46 Bb43 G43 | F43 D43 A36 | G36~ Bb33 Eb43 | F46> -6
    """,.372,.329,.987)
    play(s,32,'flair',"""
    D53 F53 Bb55 G5 | Ab56~ -3 G53 | Bb53 G53 F53 Eb53 | F55> -7 |
    G53 A53 Bb53 G53 | F53 D53 A43 D53 | Eb53 G53 Bb53 G53 | F55> -7
    """,.327,-.449)
    strings(s,32,bay,.169,False)
    pulse(s,40,reef,1.037,'reef')
    play(s,40,'trumpet',dance,.423,.166,.933)
    play(s,40,'reed',dance,.41,-.224,.913)
    play(s,40,'marimba',dance,.309,.275,.748)
    play(s,40,'flute',"""
    -6 D53 Bb43 | F53 D53 Bb43 F43 | -3 Bb43 G53 Eb53 | F56> -6 |
    D56~ Bb46 | Eb56~ G56 | F55 Eb5 C53 A43 | D55> -7
    """,.274,-.389)
    strings(s,44,reef[4:],[.164,.186,.203,.159],True)
    s.put(47,0,'splash',57,2.573,.087,.468)
    s.chord(47,0,'harp','Bb2 F3 Bb3 D4 F4 Bb4',2.483,.37,-.313,strum=.056)
    pulse(s,48,bay[:4],1.128,'intro')
    play(s,48,'marimba',"""
    Bb43 F42 Bb4 D53~ -3 | Eb53 C53 Ab43 -3 | G43 Bb42 D5 Eb53 G53 | F55> -7
    """,.474,.173,.801)
    play(s,50,'hs',"""
    Eb43! -3 Bb43 -3 | C43 -3 F43 -3
    """,.291,.362,.623)
    hits(s,51,'tom','--------5367',[64,61,57,54],.437,.318,third)
    for e in s.events:
        e.start=(e.start+s.at[52]-s.at[48])%s.at[52]
    s.tempi=s.tempi[48:]+s.tempi[:48]
    s.at=Song('ring',s.title,s.tempi).at
    return s

if __name__=='__main__':ring().render()
