//! The mixer as the user sees it: things that sound, things that listen, and cables between them.
//!
//! A program with one cable is simply in that device. With more, it gets a channel of its own that nobody
//! sees, and the cables are the copies of that channel. `connect` and `disconnect` say what has to be done;
//! they only look at a `World`, so that they can be tried without sound.
//!
//! A program that is moved from one device to another may hear it, and some stop: whatever is taken out leaves
//! the rest as it was. The channel that is not needed any more goes when the program is silent (`spare_ones`).

use super::{Bus, Leg, IN, OUT};
use crate::audio_home::{self, Program, Side};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Node {
    /// A program that sounds, by its key.
    App(String),
    Mic(String),
    /// Mixers that the user has made: what goes into them comes out of them.
    Channel(String),
    Combined(String),
    Out(String),
    /// A program that listens, by its key.
    Listener(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cable {
    pub from: Node,
    pub to: Node,
    /// The copy that it is, as channel and device. Without one, it has the volume of the program.
    pub leg: Option<(String, Leg)>,
    /// Nobody has put it: the program goes wherever the main one is.
    pub follows: bool,
}

/// What there is, as it was asked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct World {
    pub sounding: Vec<Program>,
    pub listening: Vec<Program>,
    pub main_out: String,
    pub main_in: String,
    pub buses: Vec<Bus>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Everything of the program goes to this device, or follows the main one.
    Choose(Side, String, Option<String>),
    /// A channel only for this program, with these cables, and the program in it.
    Own(Side, String, Vec<Leg>),
    Plug(String, String),
    Unplug(String, String),
    Remove(String),
}

fn leg(device: &str) -> Leg {
    Leg { device: device.into(), volume: 100, muted: false }
}

impl World {
    pub fn now() -> Self {
        Self {
            sounding: audio_home::programs(Side::Out),
            listening: audio_home::programs(Side::In),
            main_out: audio_home::view(Side::Out).main,
            main_in: audio_home::view(Side::In).main,
            buses: super::all(),
        }
    }

    fn programs(&self, side: Side) -> &[Program] {
        if side == Side::Out { &self.sounding } else { &self.listening }
    }

    fn main(&self, side: Side) -> &str {
        if side == Side::Out { &self.main_out } else { &self.main_in }
    }

    fn program(&self, side: Side, key: &str) -> Option<&Program> {
        self.programs(side).iter().find(|p| p.key == key)
    }

    fn bus(&self, node: &str) -> Option<&Bus> {
        self.buses.iter().find(|b| b.node() == node)
    }

    /// The hidden channel of a program, if it is in it.
    pub fn own(&self, side: Side, key: &str) -> Option<&Bus> {
        let want = self.program(side, key)?.want.as_deref()?;
        self.bus(want).filter(|b| b.own.as_deref() == Some(key))
    }

    /// Where a program is, without the hidden channel in the middle.
    fn places(&self, side: Side, key: &str) -> Vec<Leg> {
        if let Some(own) = self.own(side, key) {
            return own.legs.clone();
        }
        let want = self.program(side, key).and_then(|p| p.want.clone());
        let device = want.unwrap_or_else(|| self.main(side).to_string());
        if device.is_empty() { Vec::new() } else { vec![leg(&device)] }
    }

    /// What a device is on the board, as somewhere to go.
    fn target(&self, side: Side, device: &str) -> Node {
        match (side, device) {
            (Side::Out, d) if d.starts_with(OUT) => Node::Channel(d.into()),
            (Side::Out, d) => Node::Out(d.into()),
            (Side::In, d) if d.starts_with(IN) => Node::Combined(d.into()),
            // What sounds in a channel, or in the hidden one of a program
            (Side::In, d) if d.starts_with(OUT) => {
                let node = d.trim_end_matches(".monitor");
                match self.bus(node).and_then(|b| b.own.clone()) {
                    Some(key) => Node::App(key),
                    None => Node::Channel(node.into()),
                }
            }
            (Side::In, d) if d.ends_with(".monitor") => Node::Out(d.trim_end_matches(".monitor").into()),
            (Side::In, d) => Node::Mic(d.into()),
        }
    }

    pub fn cables(&self) -> Vec<Cable> {
        let mut all = Vec::new();
        for side in [Side::Out, Side::In] {
            let mut add = |device: &str, other: Node, leg: Option<(String, Leg)>, follows: bool| {
                let far = self.target(side, device);
                let (from, to) = if side == Side::Out { (other, far) } else { (far, other) };
                all.push(Cable { from, to, leg, follows });
            };
            for p in self.programs(side) {
                let me = if side == Side::Out { Node::App(p.key.clone()) } else { Node::Listener(p.key.clone()) };
                let own = self.own(side, &p.key).map(Bus::node);
                for l in self.places(side, &p.key) {
                    add(&l.device.clone(), me.clone(), own.clone().map(|o| (o, l)), p.want.is_none());
                }
            }
            for b in self.buses.iter().filter(|b| b.side == side && b.own.is_none()) {
                let me = if side == Side::Out { Node::Channel(b.node()) } else { Node::Combined(b.node()) };
                for l in &b.legs {
                    add(&l.device, me.clone(), Some((b.node(), l.clone())), false);
                }
            }
        }
        all
    }

    /// Puts a program also in this device.
    fn join(&self, side: Side, key: &str, device: &str) -> Vec<Step> {
        if let Some(own) = self.own(side, key) {
            return if own.leg(device).is_some() { Vec::new() } else { vec![Step::Plug(own.node(), device.into())] };
        }
        let mut places = self.places(side, key);
        if places.iter().any(|l| l.device == device) || places.is_empty() {
            // It was there because it is the main one: now, because the user says so
            return vec![Step::Choose(side, key.into(), Some(device.into()))];
        }
        places.push(leg(device));
        vec![Step::Own(side, key.into(), places)]
    }

    fn leave(&self, side: Side, key: &str, device: &str) -> Vec<Step> {
        let Some(own) = self.own(side, key) else {
            // Without any cable it does not sound anywhere: that is a channel that goes nowhere
            return vec![Step::Own(side, key.into(), Vec::new())];
        };
        vec![Step::Unplug(own.node(), device.into())]
    }

    /// Programs that are silent, with a channel for only one cable as it comes: nothing has to be in the middle.
    pub fn spare_ones(&self) -> Vec<Step> {
        let mut steps = Vec::new();
        for side in [Side::Out, Side::In] {
            for p in self.programs(side).iter().filter(|p| !p.running) {
                let Some(own) = self.own(side, &p.key) else { continue };
                let [one] = own.legs.as_slice() else { continue };
                let heard = format!("{}.monitor", own.node());
                if one.volume == 100 && !one.muted && !self.buses.iter().any(|b| b.leg(&heard).is_some()) {
                    steps.push(Step::Choose(side, p.key.clone(), Some(one.device.clone())));
                    steps.push(Step::Remove(own.node()));
                }
            }
        }
        steps
    }

    /// One end of a cable goes somewhere else. The new one is there before the old one goes.
    pub fn replace(&self, old: &Cable, from: &Node, to: &Node) -> Option<Vec<Step>> {
        // The only one that a program has: it goes from one device to the other, without a channel
        let alone = |side: Side, key: &str| self.own(side, key).is_none();
        match (from, to) {
            (Node::App(key), Node::Out(d) | Node::Channel(d)) if old.from == *from && matches!(old.to, Node::Out(_) | Node::Channel(_)) && alone(Side::Out, key) => {
                return Some(vec![Step::Choose(Side::Out, key.clone(), Some(d.clone()))]);
            }
            (Node::Mic(d) | Node::Combined(d), Node::Listener(key)) if old.to == *to && alone(Side::In, key) => {
                return Some(vec![Step::Choose(Side::In, key.clone(), Some(d.clone()))]);
            }
            _ => {}
        }
        let mut steps = self.connect(from, to)?;
        let then = self.after(&steps);
        // It may be another copy now, in the same place
        let there = then.cables().into_iter().find(|c| c.from == old.from && c.to == old.to);
        steps.extend(there.map(|c| then.disconnect(&c)).unwrap_or_default());
        Some(steps)
    }

    /// The steps so that `from` can be listened to, and the device that it is then.
    fn as_source(&self, from: &Node) -> Option<(Vec<Step>, String)> {
        Some(match from {
            Node::Mic(d) | Node::Combined(d) => (Vec::new(), d.clone()),
            Node::Channel(n) => (Vec::new(), format!("{n}.monitor")),
            Node::App(key) => match self.own(Side::Out, key) {
                Some(own) => (Vec::new(), format!("{}.monitor", own.node())),
                None => {
                    let node = format!("{OUT}{}", super::free_id(&self.buses));
                    (vec![Step::Own(Side::Out, key.clone(), self.places(Side::Out, key))], format!("{node}.monitor"))
                }
            },
            Node::Out(_) | Node::Listener(_) => return None,
        })
    }

    /// `None`: a cable cannot go there.
    pub fn connect(&self, from: &Node, to: &Node) -> Option<Vec<Step>> {
        let plug = |bus: &str, device: &str| {
            let there = self.bus(bus).is_some_and(|b| b.leg(device).is_some());
            if there { Vec::new() } else { vec![Step::Plug(bus.into(), device.into())] }
        };
        Some(match (from, to) {
            (Node::App(key), Node::Out(d) | Node::Channel(d)) => self.join(Side::Out, key, d),
            (Node::Channel(c), Node::Out(d)) => plug(c, d),
            (_, Node::Combined(c)) if !matches!(from, Node::Combined(_)) => {
                let (mut steps, device) = self.as_source(from)?;
                steps.extend(plug(c, &device));
                steps
            }
            (_, Node::Listener(key)) => {
                let (mut steps, device) = self.as_source(from)?;
                steps.extend(self.after(&steps).join(Side::In, key, &device));
                steps
            }
            _ => return None,
        })
    }

    pub fn disconnect(&self, cable: &Cable) -> Vec<Step> {
        let device = |node: &Node| match node {
            Node::App(key) => self.own(Side::Out, key).map(|o| format!("{}.monitor", o.node())),
            Node::Channel(n) if !matches!(cable.to, Node::Channel(_)) => Some(format!("{n}.monitor")),
            Node::Out(d) if *node == cable.from => Some(format!("{d}.monitor")),
            Node::Mic(d) | Node::Combined(d) | Node::Channel(d) | Node::Out(d) => Some(d.clone()),
            Node::Listener(_) => None,
        };
        match (&cable.from, &cable.to) {
            (Node::App(key), Node::Out(d) | Node::Channel(d)) => self.leave(Side::Out, key, d),
            (Node::Channel(c), Node::Out(d)) => vec![Step::Unplug(c.clone(), d.clone())],
            (from, Node::Combined(c)) => device(from).map(|d| Step::Unplug(c.clone(), d)).into_iter().collect(),
            (from, Node::Listener(key)) => device(from).map(|d| self.leave(Side::In, key, &d)).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// The program goes again wherever the main one is.
    pub fn follow(&self, side: Side, key: &str) -> Vec<Step> {
        let mut steps = vec![Step::Choose(side, key.into(), None)];
        steps.extend(self.own(side, key).map(|o| Step::Remove(o.node())));
        steps
    }

    /// How everything will be after these steps.
    fn after(&self, steps: &[Step]) -> World {
        let mut w = self.clone();
        for s in steps {
            match s {
                Step::Choose(side, key, device) => w.put(*side, key, device.clone()),
                Step::Own(side, key, legs) => {
                    let id = super::free_id(&w.buses);
                    let bus = Bus { id, name: String::new(), side: *side, legs: legs.clone(), own: Some(key.clone()) };
                    w.put(*side, key, Some(bus.node()));
                    w.buses.push(bus);
                }
                Step::Plug(node, device) => w.buses.iter_mut().filter(|b| b.node() == *node).for_each(|b| b.legs.push(leg(device))),
                Step::Unplug(node, device) => w.buses.iter_mut().filter(|b| b.node() == *node).for_each(|b| b.legs.retain(|l| l.device != *device)),
                Step::Remove(node) => w.buses.retain(|b| b.node() != *node),
            }
        }
        w
    }

    fn put(&mut self, side: Side, key: &str, want: Option<String>) {
        let all = if side == Side::Out { &mut self.sounding } else { &mut self.listening };
        all.iter_mut().filter(|p| p.key == key).for_each(|p| p.want = want.clone());
    }
}

/// Does it with the real sound.
pub fn run(steps: Vec<Step>) {
    for s in steps {
        match s {
            Step::Choose(side, key, device) => audio_home::choose_program(side, &key, device),
            Step::Own(side, key, legs) => {
                let node = super::add_own(side, &key, legs);
                audio_home::choose_program(side, &key, Some(node));
            }
            Step::Plug(node, device) => super::use_device(&node, &device, true),
            Step::Unplug(node, device) => super::use_device(&node, &device, false),
            Step::Remove(node) => super::remove(&node),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> World {
        let program = |key: &str| Program { key: key.into(), want: None, running: true };
        World { sounding: vec![program("juego"), program("musica")], listening: vec![program("discord")], main_out: "bocinas".into(), main_in: "mic".into(), buses: Vec::new() }
    }

    fn app(k: &str) -> Node {
        Node::App(k.into())
    }

    fn out(d: &str) -> Node {
        Node::Out(d.into())
    }

    /// The cables of a node, sorted.
    fn ends(w: &World, n: &Node) -> Vec<Node> {
        let mut all: Vec<Node> = w.cables().into_iter().filter_map(|c| if c.from == *n { Some(c.to) } else if c.to == *n { Some(c.from) } else { None }).collect();
        all.sort_by_key(|n| format!("{n:?}"));
        all
    }

    fn plug(w: &World, from: &Node, to: &Node) -> World {
        w.after(&w.connect(from, to).expect("it can go there"))
    }

    fn unplug(w: &World, from: &Node, to: &Node) -> World {
        let c = w.cables().into_iter().find(|c| c.from == *from && c.to == *to).expect("there is a cable");
        w.after(&w.disconnect(&c))
    }

    #[test]
    fn a_program_in_several_outputs() {
        let w = world();
        assert!(w.cables().iter().all(|c| c.follows) && ends(&w, &app("juego")) == [out("bocinas")]);
        let w = plug(&w, &app("juego"), &out("audifonos"));
        assert_eq!(ends(&w, &app("juego")), [out("audifonos"), out("bocinas")]);
        assert_eq!(ends(&w, &app("musica")), [out("bocinas")]);
        assert!(w.connect(&app("juego"), &out("audifonos")).unwrap().is_empty());
        let w = plug(&w, &app("juego"), &out("tele"));
        assert_eq!((ends(&w, &app("juego")).len(), w.buses.len()), (3, 1));
        // With only one left it is not touched while it sounds: the channel goes later
        let mut w = unplug(&unplug(&w, &app("juego"), &out("tele")), &app("juego"), &out("bocinas"));
        assert_eq!((ends(&w, &app("juego")), w.buses.len()), (vec![out("audifonos")], 1));
        assert!(w.spare_ones().is_empty());
        w.sounding[0].running = false;
        let w = w.after(&w.spare_ones());
        assert_eq!((ends(&w, &app("juego")), w.buses.len()), (vec![out("audifonos")], 0));
        // And with none, silence
        let w = unplug(&w, &app("juego"), &out("audifonos"));
        assert!(ends(&w, &app("juego")).is_empty() && w.buses.len() == 1);
        let w = plug(&w, &app("juego"), &out("bocinas"));
        assert_eq!(ends(&w, &app("juego")), [out("bocinas")]);
        let w = w.after(&w.follow(Side::Out, "juego"));
        assert!(w.buses.is_empty() && w.cables()[0].follows);
    }

    #[test]
    fn a_volume_of_its_own_is_kept() {
        let mut w = plug(&world(), &app("juego"), &out("audifonos"));
        w.buses[0].legs[0].volume = 40;
        let mut w = unplug(&w, &app("juego"), &out("audifonos"));
        w.sounding[0].running = false;
        assert_eq!((w.spare_ones().len(), w.buses.len(), w.buses[0].legs[0].volume), (0, 1, 40));
    }

    #[test]
    fn an_end_goes_somewhere_else() {
        let cable = |w: &World, from: &Node, to: &Node| w.cables().into_iter().find(|c| c.from == *from && c.to == *to).unwrap();
        // Alone: no channel in the middle, and never in silence
        let w = world();
        let steps = w.replace(&cable(&w, &app("juego"), &out("bocinas")), &app("juego"), &out("tele")).unwrap();
        assert_eq!(steps, [Step::Choose(Side::Out, "juego".into(), Some("tele".into()))]);
        let w = plug(&w, &app("juego"), &out("audifonos"));
        let w = w.after(&w.replace(&cable(&w, &app("juego"), &out("bocinas")), &app("juego"), &out("tele")).unwrap());
        assert_eq!(ends(&w, &app("juego")), [out("audifonos"), out("tele")]);
        // To another program
        let w = w.after(&w.replace(&cable(&w, &app("juego"), &out("tele")), &app("musica"), &out("tele")).unwrap());
        assert_eq!((ends(&w, &app("juego")), ends(&w, &app("musica"))), (vec![out("audifonos")], vec![out("bocinas"), out("tele")]));
    }

    #[test]
    fn several_things_to_listen_to() {
        let (discord, mic2) = (Node::Listener("discord".into()), Node::Mic("mic2".into()));
        let w = plug(&world(), &mic2, &discord);
        assert_eq!(ends(&w, &discord), [Node::Mic("mic".into()), mic2.clone()]);
        // A program that sounds, heard by another one: it goes on where it was
        let w = plug(&w, &app("musica"), &discord);
        assert_eq!(ends(&w, &discord), [app("musica"), Node::Mic("mic".into()), mic2.clone()]);
        assert_eq!(ends(&w, &app("musica")), [discord.clone(), out("bocinas")]);
        let w = unplug(&w, &app("musica"), &discord);
        assert_eq!(ends(&w, &discord).len(), 2);
        // The same with a program that had nothing before, from the main microphone
        let w = plug(&world(), &app("musica"), &discord);
        assert_eq!(ends(&w, &discord), [app("musica"), Node::Mic("mic".into())]);
    }

    #[test]
    fn mixers_of_the_user() {
        let mut w = world();
        w.buses.push(Bus { id: "1".into(), name: "Todo".into(), side: Side::Out, legs: Vec::new(), own: None });
        w.buses.push(Bus { id: "2".into(), name: "Micro".into(), side: Side::In, legs: Vec::new(), own: None });
        let (channel, micro) = (Node::Channel("miau_out_1".into()), Node::Combined("miau_in_2".into()));
        let w = plug(&w, &app("juego"), &channel);
        let w = plug(&w, &channel, &out("tele"));
        let w = plug(&w, &channel, &micro);
        let w = plug(&w, &micro, &Node::Listener("discord".into()));
        assert_eq!(ends(&w, &channel), [app("juego"), micro.clone(), out("tele")]);
        assert_eq!(ends(&w, &micro), [channel.clone(), Node::Listener("discord".into())]);
        let w = unplug(&w, &channel, &micro);
        assert_eq!(ends(&w, &channel), [app("juego"), out("tele")]);
        for (a, b) in [(&channel, &channel), (&out("tele"), &micro), (&micro, &out("tele")), (&Node::Mic("mic".into()), &out("tele")), (&channel, &app("juego"))] {
            assert_eq!(w.connect(a, b), None);
        }
    }
}
