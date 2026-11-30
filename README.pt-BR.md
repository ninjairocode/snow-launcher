<p align="center">
  <img src="data/icons/io.github.ninjairocode.SnowLauncher.svg" width="128" height="128" alt="Snow, um boxer branco de chapéu de mago, espiando da casinha">
</p>

<h1 align="center">Snow Launcher</h1>

<p align="center">
  Mantém o Battle.net oficial bem configurado e vigiado no Linux.
</p>

<p align="center">
  <a href="https://github.com/ninjairocode/snow-launcher/actions/workflows/ci.yml"><img src="https://github.com/ninjairocode/snow-launcher/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/licen%C3%A7a-GPL--3.0--or--later-blue" alt="Licença: GPL-3.0-or-later">
  <img src="https://img.shields.io/badge/assistido%20por%20IA-sim-8a2be2" alt="Projeto Assistido por IA">
</p>

<p align="center"><a href="README.md">Read in English</a></p>

---

> **Em desenvolvimento inicial (v0.3).** O Snow Launcher monta e vigia o
> próprio ambiente do Battle.net, com uma janela do GNOME e um ícone na
> bandeja. Funciona na máquina do mantenedor; em outras, espere arestas.

## O que é

Jogar títulos da Blizzard no Linux normalmente significa rodar o Battle.net
no Wine ou no Proton por um launcher genérico. Funciona, mas quebra de jeitos
conhecidos. O Snow Launcher é um companheiro focado nesse cenário:

- **Uma "casinha" própria para o Battle.net.** Um prefixo do Wine feito para
  o Battle.net com o [umu](https://github.com/Open-Wine-Components/umu-launcher)
  e o Proton que você escolher (GE-Proton por padrão, ou qualquer um que o
  ProtonPlus instalou), em Windows 11 e na escala do seu desktop, para o
  Battle.net ficar legível.
- **Instala o Battle.net com segurança.** Nunca embute nem baixa o instalador
  da Blizzard: você baixa no navegador, e o Snow confere a assinatura digital
  da Blizzard antes de rodar.
- **Traz os seus jogos.** Importa um jogo do Lutris ou da Steam para a
  biblioteca dele, numa cópia instantânea no Btrfs/XFS; o original continua
  funcionando.
- **Um clique para jogar.** Uma janela e um ícone na bandeja com os seus
  jogos (os ícones vêm dos próprios arquivos do jogo) e o progresso da
  inicialização do Battle.net.
- **Sem suspensão automática enquanto você joga**, e **um aviso quando a
  conexão do jogo morre** depois de uma queda, em vez de o jogo ficar
  desconectado em silêncio por uns 15 minutos.
- **O Battle.net volta conectado depois de uma suspensão:** com a rede de
  volta, o Snow o fecha e reabre (nunca com um jogo aberto; dá para desligar
  nas Preferências).
- **MangoHud e GameMode opcionais**, usando os que você instalou.
- **Seguro por desenho:** simulação antes (dry-run), backup antes de mudar,
  caminho de volta para tudo, e nunca fecha um jogo aberto.

## O que não é

- **Não é um cliente alternativo do Battle.net.** Nunca conversa com os
  servidores da Blizzard nem mexe nas suas credenciais; o login é sempre pelo
  app oficial.
- **Não é ferramenta de trapaça ou mod.** Não injeta código nos jogos, não lê
  nem altera a memória deles e não contorna anti-cheat.
- Só mexe nos processos do próprio prefixo, identificados pelo `WINEPREFIX`;
  um Battle.net rodando em outro lugar (Lutris, Steam) nunca é tocado.

## Requisitos

- Linux com systemd (logind) e NetworkManager
- GNOME com a extensão AppIndicator para o ícone da bandeja (desenvolvido no
  Fedora; a base mínima é o Ubuntu 24.04: GTK 4.14, libadwaita 1.5)
- Um Proton: o GE-Proton é o recomendado (por exemplo, do
  [ProtonPlus](https://github.com/Vysp3r/ProtonPlus)); sem ele, o Snow usa
  outro que encontrar, como o Proton da Valve, instalado pela Steam
- Python 3, que quase toda distribuição já tem (para o
  [umu-launcher](https://github.com/Open-Wine-Components/umu-launcher), que o
  Snow já traz)

## Instalar

### Fedora (COPR)

```sh
sudo dnf copr enable ninjairocode/snow-launcher
sudo dnf install snow-launcher
```

Depois abra o **Snow Launcher** pelo menu de aplicativos. Com o COPR ativado,
o Snow também aparece na loja do GNOME (GNOME Software).

### Qualquer distribuição (AppImage)

1. Baixe `Snow_Launcher-<versão>-x86_64.AppImage` na
   [última versão](https://github.com/ninjairocode/snow-launcher/releases/latest).
2. Coloque numa pasta sua onde ele possa ficar, como `~/Applications` (é ali
   que ele se atualiza).
3. Torne executável e abra:

   ```sh
   chmod +x ~/Applications/Snow_Launcher-*-x86_64.AppImage
   ~/Applications/Snow_Launcher-*-x86_64.AppImage
   ```

   Ou, no gerenciador de arquivos: Propriedades → "Executável como
   programa", e depois dois cliques.

### Primeira vez

Na primeira vez, o Snow se configura sozinho: cria a "casinha" do Battle.net e
liga o serviço de fundo (o ícone da bandeja e as proteções enquanto você
joga); a AppImage também se adiciona ao menu de aplicativos. Se não houver
nenhum Proton, ele diz o que instalar.

Depois, na janela: **Open Download Page** para baixar o instalador do
Battle.net no navegador, **Install Battle.net**, faça o login e **Import** os
seus jogos do Lutris ou da Steam (ou instale pelo Battle.net). **Play** abre um
jogo pelo Battle.net.

### Atualizações

Pelo COPR, as atualizações chegam com as do sistema (`sudo dnf upgrade`, ou a
loja do GNOME).

Na AppImage, uma vez por dia o Snow pergunta ao GitHub se há versão nova. Se
houver, uma faixa oferece **Update**: a AppImage nova é baixada, conferida
pela assinatura do mantenedor e posta no lugar da antiga, que fica guardada
como `.previous`. Dá para desligar nas Preferências. O que mudou em cada versão está no
[changelog](CHANGELOG.md) (em inglês).

## Instalar a partir do código

Para desenvolvimento. Precisa do [Rust](https://rustup.rs/) 1.85 ou mais novo e
dos pacotes de desenvolvimento do GTK 4 e da libadwaita. O umu-launcher vem
embutido, como na AppImage (`third_party/umu-launcher/`).

```sh
git clone https://github.com/ninjairocode/snow-launcher.git
cd snow-launcher
cargo install --locked --path crates/snowlauncher-daemon   # snowd
cargo install --locked --path crates/snowlauncher-cli      # snowctl
cargo install --locked --path crates/snowlauncher-gui      # a janela
snowctl service install   # o snowd como serviço, iniciado com a sessão
snowctl house create      # a casinha (a janela também cria na primeira vez)
```

Uma instalação a partir do código não se atualiza sozinha: rode de novo as
linhas `cargo install` depois de um `git pull`. Tudo também existe no `snowctl`
(`snowctl --help`):

```sh
snowctl status            # o que o snowd está vendo
snowctl games             # os jogos da biblioteca
snowctl play wowf         # abrir um jogo pelo Battle.net
snowctl import            # jogos que outros launchers têm
snowctl doctor            # problemas conhecidos nos logs recentes do Battle.net
```

## Gerar a AppImage

```sh
packaging/appimage/build.sh   # precisa do podman; compila num contêiner Ubuntu 24.04
```

O resultado, `target/appimage/Snow_Launcher-<versão>-x86_64.AppImage`, roda no
Ubuntu 24.04 e em distribuições mais novas. Sem argumento abre a janela; com
`snowctl …` ou `snowd`, roda os outros dois programas.

## Como funciona

- O `snowd`, um daemon pequeno, vigia os processos da casinha, escuta a
  suspensão e o retorno (logind) e a rede (NetworkManager), pede ao desktop
  para não suspender enquanto um jogo roda, lê o estado das conexões TCP dos
  jogos em `/proc` (sem root) e mostra o ícone da bandeja.
- O `snowctl` é a ferramenta de linha de comando; o `snow-launcher` é a
  janela do GNOME (Relm4 e libadwaita).
- Eles conversam por D-Bus, no barramento da sessão
  (`io.github.ninjairocode.SnowLauncher1`).

O projeto, as decisões e os motivos estão no [`project.md`](project.md).
Medições do uso real estão em [`docs/experimentos.md`](docs/experimentos.md).

## Projeto Assistido por IA

O Snow Launcher é desenvolvido com a ajuda do Claude (Anthropic). Toda
mudança é revisada, testada e commitada por um mantenedor humano, e os
commits com ajuda significativa de IA levam o trailer `Assisted-by:`.

## Não afiliado à Blizzard

O Snow Launcher é um projeto independente, sem afiliação, endosso ou
patrocínio da Blizzard Entertainment. Battle.net, World of Warcraft e os
outros nomes citados são marcas de seus respectivos donos.

## Licença

[GPL-3.0-or-later](LICENSE).

---

<sub>Para o Snow: boxer branco, mancha caramelo no olho, sorriso torto,
piscadinha de lado. Agora mago oficial do projeto.</sub>
