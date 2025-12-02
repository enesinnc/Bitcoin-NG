pub mod worker;
use log::info;
use crossbeam::channel::{unbounded, Receiver, Sender, TryRecvError};
use std::time;
use std::thread;
use crate::blockchain::{Blockchain};
use std::sync::{Arc, Mutex};
use crate::types::block::{Block, generate_block, MicroBlock, MicroBlockHeader};
use crate::types::mempool::Mempool;
use crate::types::hash::H256;
use crate::types::hash::Hashable;
use crate::types::transaction::SignedTransaction;
use crate::types::merkle::MerkleTree;
use ring::signature::{Ed25519KeyPair, KeyPair};
use crate::types::key_pair;

enum ControlSignal {
    Start(u64), 
    Update, 
    Exit,
}

enum OperatingState {
    Paused,
    Run(u64),
    ShutDown,
}

pub struct Context {
    control_chan: Receiver<ControlSignal>,
    operating_state: OperatingState,
    finished_block_chan: Sender<Block>,
    blockchain: Arc<Mutex<Blockchain>>,
    mempool: Arc<Mutex<Mempool>>,
    am_i_leader: Arc<Mutex<bool>>,
    my_keypair: Ed25519KeyPair,
}

#[derive(Clone)]
pub struct Handle {
    control_chan: Sender<ControlSignal>,
}

pub fn new(blockchain: &Arc<Mutex<Blockchain>>, mempool: &Arc<Mutex<Mempool>>) -> (Context, Handle, Receiver<Block>) {
    let (signal_chan_sender, signal_chan_receiver) = unbounded();
    let (finished_block_sender, finished_block_receiver) = unbounded();

    let ctx = Context {
        control_chan: signal_chan_receiver,
        operating_state: OperatingState::Paused,
        finished_block_chan: finished_block_sender,
        blockchain: Arc::clone(blockchain),
        mempool: Arc::clone(mempool),
        am_i_leader: Arc::new(Mutex::new(false)),
        my_keypair: crate::types::key_pair::random(),
    };

    let handle = Handle {
        control_chan: signal_chan_sender,
    };

    (ctx, handle, finished_block_receiver)
}

#[cfg(any(test,test_utilities))]
fn test_new() -> (Context, Handle, Receiver<Block>) {
    let blockchain = Arc::new(Mutex::new(Blockchain::new()));
    let mempool = Arc::new(Mutex::new(Mempool::new()));
    new(&blockchain, &mempool)
}

impl Handle {
    pub fn exit(&self) {
        self.control_chan.send(ControlSignal::Exit).unwrap();
    }

    pub fn start(&self, lambda: u64) {
        self.control_chan
            .send(ControlSignal::Start(lambda))
            .unwrap();
    }

    pub fn update(&self) {
        self.control_chan.send(ControlSignal::Update).unwrap();
    }
}

impl Context {
    pub fn start(mut self) {
        thread::Builder::new()
            .name("miner".to_string())
            .spawn(move || {
                self.miner_loop();
            })
            .unwrap();
        info!("Miner initialized into paused mode");
    }

    fn miner_loop(&mut self) {
        // main mining loop
        loop {
            let is_leader = *self.am_i_leader.lock().unwrap();

            if !is_leader {
                // MODE 1: Mine for keyblocks (PoW-based leader election)
                // Keyblocks do NOT contain transactions - they only establish leadership
                let parent = self.blockchain.lock().unwrap().tip();

                // check and react to control signals
                match self.operating_state {
                    OperatingState::Paused => {
                        let signal = self.control_chan.recv().unwrap();
                        match signal {
                            ControlSignal::Exit => {
                                info!("Miner shutting down");
                                self.operating_state = OperatingState::ShutDown;
                            }
                            ControlSignal::Start(i) => {
                                info!("Miner starting in continuous mode with lambda {}", i);
                                self.operating_state = OperatingState::Run(i);
                            }
                            ControlSignal::Update => {
                                // in paused state, don't need to update
                            }
                        };
                        continue;
                    }
                    OperatingState::ShutDown => {
                        return;
                    }
                    _ => match self.control_chan.try_recv() {
                        Ok(signal) => {
                            match signal {
                                ControlSignal::Exit => {
                                    info!("Miner shutting down");
                                    self.operating_state = OperatingState::ShutDown;
                                }
                                ControlSignal::Start(i) => {
                                    info!("Miner starting in continuous mode with lambda {}", i);
                                    self.operating_state = OperatingState::Run(i);
                                }
                                ControlSignal::Update => {
                                    unimplemented!()
                                }
                            };
                        }
                        Err(TryRecvError::Empty) => {}
                        Err(TryRecvError::Disconnected) => panic!("Miner control channel detached"),
                    },
                }
                if let OperatingState::ShutDown = self.operating_state {
                    return;
                }

                // Try to mine a keyblock (empty block for leader election)
                let difficulty = self.blockchain.lock().unwrap().get_difficulty();
                let empty_txs: Vec<SignedTransaction> = Vec::new();
                let block = generate_block(&parent, &difficulty, &empty_txs);

                if block.hash() <= difficulty {
                    println!("from miner: keyblock mined successfully - became leader!");

                    // Won PoW - became leader!
                    *self.am_i_leader.lock().unwrap() = true;

                    // Keyblock doesn't change state, but we need to insert it into blockchain
                    self.finished_block_chan.send(block.clone()).expect("Send finished block error");
                }

                // Sleep with lambda interval in non-leader mode
                if let OperatingState::Run(i) = self.operating_state {
                    if i != 0 {
                        let interval = time::Duration::from_micros(i as u64);
                        thread::sleep(interval);
                    }
                }
            } else {
                // MODE 2: Generate microblocks as leader
                // ONLY microblocks contain transactions - keyblocks do not
                let mut txs: Vec<SignedTransaction> = Vec::new();
                let mut count = 0;

                // Get transactions from mempool (up to 100 per microblock)
                {
                    let mut mempool = self.mempool.lock().unwrap();
                    for (_, tx) in mempool.transactions.iter() {
                        txs.push(tx.clone());
                        count += 1;
                        if count == 100 {
                            break;
                        }
                    }
                }

                if !txs.is_empty() {
                    let keyblock_hash = self.blockchain.lock().unwrap().current_keyblock;
                    let microblock = self.generate_microblock(&keyblock_hash, &txs);

                    self.blockchain.lock().unwrap().insert_microblock(&microblock);
                    println!("from miner: microblock generated with {} transactions", txs.len());

                    // Remove transactions from mempool after including in microblock
                    {
                        let mut mempool = self.mempool.lock().unwrap();
                        for tx in txs.iter() {
                            mempool.transactions.remove(&tx.hash());
                        }
                    }
                }

                // Generate microblocks frequently (every 1 second)
                thread::sleep(time::Duration::from_secs(1));

                // Check for control signals (to support exit in leader mode)
                match self.control_chan.try_recv() {
                    Ok(signal) => {
                        match signal {
                            ControlSignal::Exit => {
                                info!("Miner shutting down");
                                self.operating_state = OperatingState::ShutDown;
                                return;
                            }
                            _ => {}
                        };
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => panic!("Miner control channel detached"),
                }
            }
        }
    }

    fn generate_microblock(
        &self,
        keyblock_ref: &H256,
        transactions: &[SignedTransaction],
    ) -> MicroBlock {
        // Microblocks are the ONLY blocks that contain transactions in Bitcoin-NG
        // They are signed by the leader (no PoW required) and generated frequently
        let merkle_root = MerkleTree::new(transactions).root();

        // Get the previous microblock or keyblock hash
        let prev_microblock = self.blockchain.lock().unwrap()
            .get_microblocks_for_keyblock(keyblock_ref)
            .and_then(|mbs| mbs.last().map(|mb| mb.hash()))
            .unwrap_or(*keyblock_ref);

        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();

        let mut header = MicroBlockHeader {
            keyblock_ref: *keyblock_ref,
            prev_microblock,
            timestamp,
            merkle_root,
            signature: Vec::new(),
            leader_pubkey: self.my_keypair.public_key().as_ref().to_vec(),
        };

        let mut microblock = MicroBlock {
            header,
            data: transactions.to_vec(),
        };

        // Sign the microblock header with leader's private key
        let header_bytes = bincode::serialize(&microblock.header).unwrap();
        let signature = self.my_keypair.sign(&header_bytes);
        microblock.header.signature = signature.as_ref().to_vec();

        microblock
    }
}

// DO NOT CHANGE THIS COMMENT, IT IS FOR AUTOGRADER. BEFORE TEST

#[cfg(test)]
mod test {
    use ntest::timeout;
    use crate::types::hash::Hashable;

    #[test]
    #[timeout(60000)]
    fn miner_three_block() {
        let (miner_ctx, miner_handle, finished_block_chan) = super::test_new();
        miner_ctx.start();
        miner_handle.start(0);
        let mut block_prev = finished_block_chan.recv().unwrap();
        for _ in 0..2 {
            let block_next = finished_block_chan.recv().unwrap();
            assert_eq!(block_prev.hash(), block_next.get_parent());
            block_prev = block_next;
        }
    }
}

// DO NOT CHANGE THIS COMMENT, IT IS FOR AUTOGRADER. AFTER TEST