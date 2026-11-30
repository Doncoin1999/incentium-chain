import { ApiPromise, WsProvider } from '@polkadot/api';
import { web3Enable, web3Accounts, web3FromAddress } from '@polkadot/extension-dapp';
import { decodeAddress, encodeAddress, keccakAsU8a, isEthereumAddress } from '@polkadot/util-crypto';
import { u8aToHex, hexToU8a } from '@polkadot/util';
window.IctWallet = { ApiPromise, WsProvider, web3Enable, web3Accounts, web3FromAddress,
  decodeAddress, encodeAddress, keccakAsU8a, isEthereumAddress, u8aToHex, hexToU8a };
