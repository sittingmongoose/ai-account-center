from foley import *

@lru_cache(maxsize=30)
def cut(code,at,d,speed=1,hp=78,lp=10300):
    return smooth(capture(code,at,d,speed,hp,lp),.0007,.018)

def blend(d,*items):
    x=allocate(d)
    for y,at,vol in items:
        part=y[:seconds(d-at)].copy()
        put(x,normalize(smooth(part,.00045,.016)),at,vol)
    return normalize(x)

@lru_cache(maxsize=8)
def contact(kind):
    if kind=='skyline':
        return (blend(.13,(hit('typewriter',1.15,143,5130),0,.84),(strike('cajon',62,.09),.001,.361)),
            blend(.204,(hit('lightclunk1',.86,90,5800),0,.68),(cut(275443,11.128,.18,1.34),.013,.325)))
    if kind=='ribbon':
        c=cut(351422,.194,.121,1.5,1310,13000)
        return (blend(.139,(c,0,.97),(modes([(2264,1),(3755,.4),(4473,.38)],.037,.138),.004,.551),(c,.051,.415)),
                blend(.215,(cut(611277,.726,.223,.97,433,13300),0,.74),(tape(c,.73),.008,.68),(strike('cajon',66,.13),0,.29)))
    if kind=='columns':
        return (blend(.162,(strike('wood',53,.115),0,.614),(cut(351422,.202,.138,.728,113,4650),.011,.679)),
                blend(.253,(cut(31574,9.351,.196,.656,322,2470),0,.458),(strike('cajon',58,.19),0,.807),(cut(589868,1.007,.239,.71,114,3670),.033,.391)))
    if kind=='beams':
        c=hit('lightclunk1',1.283,74,6410)
        return (blend(.165,(c,0,.84),(tape(c,1.419),.053,.514)),
                blend(.218,(hit('rattle1',.782,114,4350),0,.631),(tape(c,.723),.079,.61),(hit('clank1',.72,61,1810),.019,.432)))
    if kind=='ring':
        lava=modes([(157,1),(453,.482),(844,.249)],.072,.198)
        return (blend(.147,(strike('bongo',56,.127),0,.75),(cut(589868,1.383,.089,1.24,343,6930),.017,.565),(lava,.001,.669)),
                blend(.225,(tape(lava,.75),.006,.512),(cut(351422,1.1,.226,.98,115,8860),.021,.429),(strike('mallet',64,.2),0,.695)))
    if kind=='stack':
        chip=blend(.093,(cut(589868,.835,.165,.801,373,5380),0,.764),(modes([(438,.44),(747,.62),(2136,.32),(4243,.21)],.014,.089),.004,.655))
        pow=strike('sand',64,.162)
        return (blend(.17,(chip,0,.867),(tape(chip,1.19),.07,.238),(pow,.027,.239)),
            blend(.22,(tape(chip,.607),0,.79),(strike('conga',54,.202),.001,.74),(tape(pow,.71),.006,.374)))
    if kind=='deck':
        rng=np.random.default_rng(673)
        drops=dapple(rng,.159,6,1.96,1.4)
        return (blend(.145,(strike('rim',58,.107),0,.72),(drops,.003,.691)),
            blend(.216,(strike('wood',59,.18),0,.742),(tape(drops,.692),.019,.487),(dapple(rng,.19,23,1.45,.93),.006,.39)))
    if kind=='heat':
        return (blend(.128,(hit('squeakyclick1',1.421,211,7800),0,.883),(modes([(1432,.84),(3461,.21),(3752,.165)],.041,.121),.003,.25)),
            blend(.23,(hit('mechanical2',1.341,122,6230),0,.772),(hit('lightclunk1',1.357,126,6200),.069,.428)))
    raise KeyError(kind)

def stroke(rng,kind,d,curve,open):
    x=allocate(d)
    v=axis(len(x))/d
    def along(code,start,pace,gain,low=143,high=6210):
        m=cut(code,start,1.74,1,low,high)
        phase=np.cumsum(pace*(1+curve*(v-.54)))
        x[:]+=np.interp(phase,np.arange(len(m)),m)*gain
    def roll(y,pace,gain,sharp=.7):
        p=rng.uniform(.003,.02)
        while p<d-.012:
            r=1+curve*(p/d-.5)
            m=tape(y,r*rng.uniform(.91,1.12))
            m=smooth(m[:seconds(.103)],.0004,.027)
            put(x,normalize(m),p,gain*rng.uniform(sharp,1))
            p+=pace/r*rng.uniform(.93,1.071)
    if kind=='skyline':
        along(275443,10.821,1.25,.732,92,3780)
        along(871704,24.12,.84,.45,76,1330)
        roll(hit('typewriter',1.12,121,3390),.138,.332)
    elif kind=='ribbon':
        along(611277,1.635,.87,.731,523,10830)
        along(261222,6.249,1.26,.436,173,4980)
        roll(contact(kind)[0],.136,.309,.32)
    elif kind=='columns':
        along(31574,9.127,.98,.47,215,2920)
        along(351422,.899,.82,.44,440,6940)
        roll(cut(589868,1.353,.182,.86,353,2540),.082,.513)
        x+=grit(rng,d,round(d*195),330,1640,.024)*.34
    elif kind=='beams':
        along(683807,.412,.624,.426,102,2910)
        roll(hit('lightclunk1',1.329,164,4650),.075,.741)
        roll(hit('rattle1',1.72,154,5430),.126,.381)
    elif kind=='ring':
        along(491300,.4,1.19,.56,99,2100)
        along(351422,1.021,1.12,.37,326,7240)
        x+=grit(rng,d,round(d*127),1420,8300,.006)*.41
        roll(contact(kind)[0],.158,.441,.612)
    elif kind=='stack':
        x+=grit(rng,d,round(d*324),512,7380,.024,.217)*.673
        roll(strike('sand',62,.122),.076,.33)
        roll(contact(kind)[0],.122,.518,.16)
        along(261222,6.43,.93,.429,159,1970)
    elif kind=='deck':
        x+=dapple(rng,d,round(d*102),1.52,1.27)*.715
        along('wave_02',.54,1.28,.473,641,10380)
        roll(strike('rim',62,.082),.13,.22)
    elif kind=='heat':
        roll(hit('squeakyclick1',1.632,186,6440),.078,.872)
        roll(hit('mechanical1',1.912,380,6200),.164,.551)
        along(683807,.832,1.291,.394,475,5440)
    if not open:x=x[::-1]
    return normalize(x.copy())
