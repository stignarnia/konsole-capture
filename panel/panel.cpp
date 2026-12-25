// A Sessions panel inside Konsole. It only shows things: the konsole-capture program does the
// work, so the panel and the app always agree.

#include <MainWindow.h>
#include <ViewManager.h>
#include <pluginsystem/IKonsolePlugin.h>
#include <session/Session.h>

#include <KActionCollection>
#include <KPluginFactory>

#include <QAction>
#include <QCoreApplication>
#include <QDBusConnection>
#include <QDir>
#include <QDockWidget>
#include <QFrame>
#include <QHBoxLayout>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLabel>
#include <QLineEdit>
#include <QPainter>
#include <QPointer>
#include <QProcess>
#include <QPushButton>
#include <QScrollArea>
#include <QShortcut>
#include <QStandardPaths>
#include <QTimer>
#include <QToolButton>
#include <QVBoxLayout>

#include <functional>

namespace
{
using Done = std::function<void(bool ok, const QByteArray &text)>;

/// One line that shortens with "…" instead of widening the panel.
class Line : public QLabel
{
public:
    explicit Line(const QString &text, bool dim = false)
        : QLabel(text)
        , _dim(dim)
    {
        setToolTip(text);
        setTextFormat(Qt::PlainText);
        setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Fixed);
    }

protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter p(this);
        QColor c = palette().color(QPalette::WindowText);
        c.setAlphaF(_dim ? 0.65 : 1.0);
        p.setPen(c);
        p.drawText(rect(), alignment() | Qt::AlignVCenter, fontMetrics().elidedText(text(), Qt::ElideRight, width()));
    }

private:
    bool _dim;
};

/// The rounded background of a session, from the colour scheme.
class Card : public QWidget
{
public:
    /// `here` tints the card of the window the panel is in.
    explicit Card(bool here = false)
        : _here(here)
    {
        setSizePolicy(QSizePolicy::Preferred, QSizePolicy::Fixed);
    }

protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        QColor c = palette().color(_here ? QPalette::Highlight : QPalette::WindowText);
        c.setAlphaF(_here ? 0.45 : 0.07);
        p.setPen(Qt::NoPen);
        p.setBrush(c);
        p.drawRoundedRect(rect(), 8, 8);
    }

private:
    bool _here;
};

class Dot : public QWidget
{
public:
    Dot()
    {
        setFixedSize(8, 8);
        setToolTip(QStringLiteral("Open"));
    }

protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        p.setPen(Qt::NoPen);
        p.setBrush(QColor(0x2e, 0xc2, 0x8a));
        p.drawEllipse(rect());
    }
};

QFont bold(QFont f)
{
    f.setWeight(QFont::DemiBold);
    return f;
}

void clear(QLayout *layout)
{
    while (QLayoutItem *item = layout->takeAt(0)) {
        if (item->widget()) {
            item->widget()->hide();
            item->widget()->deleteLater();
        } else if (item->layout()) {
            clear(item->layout());
        }
        delete item;
    }
}

class Panel : public QWidget
{
public:
    explicit Panel(Konsole::MainWindow *window)
        : _window(window)
    {
        auto *all = new QVBoxLayout(this);
        _capture = new QPushButton(QIcon::fromTheme(QStringLiteral("konsole-capture")), QStringLiteral("Capture this window"));
        _capture->setMinimumHeight(40);
        _capture->setFont(bold(font()));
        connect(_capture, &QPushButton::clicked, this, [this] {
            askName();
        });
        all->addWidget(_capture);

        auto *inside = new QWidget;
        _body = new QVBoxLayout(inside);
        _body->setContentsMargins(0, 0, 0, 0);
        auto *scroll = new QScrollArea;
        scroll->setWidget(inside);
        scroll->setWidgetResizable(true);
        scroll->setFrameShape(QFrame::NoFrame);
        scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        scroll->viewport()->setAutoFillBackground(false);
        inside->setAutoFillBackground(false);
        all->addWidget(scroll, 1);

        _note = new QLabel;
        _note->setWordWrap(true);
        _note->setTextFormat(Qt::PlainText);
        _note->hide();
        all->addWidget(_note);

        // Windows can be closed by hand, so keep the "open" marks honest.
        auto *timer = new QTimer(this);
        connect(timer, &QTimer::timeout, this, [this] {
            if (isVisible() && _window->isActiveWindow()) {
                refresh();
            }
        });
        timer->start(3000);
    }

    QSize sizeHint() const override
    {
        return {300, 400};
    }

protected:
    void showEvent(QShowEvent *e) override
    {
        QWidget::showEvent(e);
        refresh();
    }

private:
    QStringList here() const
    {
        return {QString::number(QCoreApplication::applicationPid()), QStringLiteral("/Windows/%1").arg(_window->viewManager()->managerId())};
    }

    /// Runs konsole-capture without blocking Konsole, which has to answer its questions. The
    /// process has no parent, so it outlives this window: Close closes the window it runs from.
    void run(const QStringList &args, const Done &done)
    {
        QString program = QStandardPaths::findExecutable(QStringLiteral("konsole-capture"));
        if (program.isEmpty()) {
            program = QDir::homePath() + QStringLiteral("/.local/bin/konsole-capture");
        }
        auto *p = new QProcess;
        connect(p, &QProcess::finished, p, &QObject::deleteLater);
        connect(p, &QProcess::errorOccurred, p, [p](QProcess::ProcessError e) {
            if (e == QProcess::FailedToStart) {
                p->deleteLater();
            }
        });
        connect(p, &QProcess::finished, this, [p, done](int code, QProcess::ExitStatus how) {
            const bool ok = how == QProcess::NormalExit && code == 0;
            done(ok, ok ? p->readAllStandardOutput() : p->readAllStandardError());
        });
        connect(p, &QProcess::errorOccurred, this, [done](QProcess::ProcessError e) {
            if (e == QProcess::FailedToStart) {
                done(false, "The konsole-capture program isn't installed");
            }
        });
        p->start(program, args);
    }

    void note(const QString &text)
    {
        _note->setText(text);
        _note->setVisible(!text.isEmpty());
    }

    void setBusy(const QString &doing)
    {
        _busy = !doing.isEmpty();
        _capture->setEnabled(!_busy);
        _body->parentWidget()->setEnabled(!_busy);
        note(doing);
    }

    void refresh()
    {
        if (_busy || _naming || _reading) {
            return;
        }
        _reading = true;
        run({QStringLiteral("panel")}, [this](bool ok, const QByteArray &text) {
            _reading = false;
            if (_busy || _naming) {
                return;
            }
            if (!ok) {
                note(QString::fromUtf8(text).trimmed());
            } else if (text != _shown) {
                _shown = text;
                _sessions = QJsonDocument::fromJson(text).object()[QLatin1String("sessions")].toArray();
                list();
            }
        });
    }

    /// Does something to the sessions, says how it went and shows the new list.
    void act(const QString &doing, const QStringList &args, const QString &success)
    {
        _ask.clear();
        setBusy(doing);
        run(args, [this, success](bool ok, const QByteArray &text) {
            setBusy({});
            note(ok ? success : QString::fromUtf8(text).trimmed());
            _shown.clear();
            refresh();
        });
    }

    void askName()
    {
        setBusy(QStringLiteral("Looking at this window…"));
        run(QStringList{QStringLiteral("panel")} + here(), [this](bool ok, const QByteArray &text) {
            setBusy({});
            const QJsonObject w = QJsonDocument::fromJson(text).object()[QLatin1String("window")].toObject();
            if (!ok || w.isEmpty()) {
                note(ok ? QStringLiteral("Couldn't read this window's tabs") : QString::fromUtf8(text).trimmed());
                return;
            }
            nameForm(w);
        });
    }

    void nameForm(const QJsonObject &w)
    {
        _naming = true;
        _capture->setEnabled(false);
        clear(_body);
        auto *title = new QLabel(QStringLiteral("Name"));
        title->setFont(bold(font()));
        _body->addWidget(title);
        const QString suggested = w[QLatin1String("name")].toString();
        auto *name = new QLineEdit(suggested);
        _body->addWidget(name);

        auto *card = new Card;
        auto *lines = new QVBoxLayout(card);
        for (const QJsonValue &tab : w[QLatin1String("tabs")].toArray()) {
            lines->addWidget(new Line(tab.toArray().at(0).toString()));
            lines->addWidget(new Line(tab.toArray().at(1).toString(), true));
        }
        _body->addWidget(card);

        auto *buttons = new QHBoxLayout;
        auto *cancel = new QPushButton(QStringLiteral("Cancel"));
        auto *save = new QPushButton(QStringLiteral("Save"));
        save->setDefault(true);
        buttons->addStretch();
        buttons->addWidget(cancel);
        buttons->addWidget(save);
        _body->addLayout(buttons);
        _body->addStretch();

        const auto back = [this] {
            _naming = false;
            _capture->setEnabled(true);
            list();
        };
        const auto go = [this, name, suggested, back] {
            const QString typed = name->text().trimmed();
            const QString final = typed.isEmpty() ? suggested : typed;
            back();
            act(QStringLiteral("Saving…"), QStringList{QStringLiteral("capture")} + here() + QStringList{final}, QStringLiteral("Saved “%1”.").arg(final));
        };
        connect(cancel, &QPushButton::clicked, this, back);
        connect(save, &QPushButton::clicked, this, go);
        connect(name, &QLineEdit::returnPressed, this, go);
        auto *escape = new QShortcut(Qt::Key_Escape, name, nullptr, nullptr, Qt::WidgetShortcut);
        connect(escape, &QShortcut::activated, this, back);
        name->setFocus();
        name->selectAll();
    }

    void checkClose(const QString &id, const QString &name)
    {
        setBusy(QStringLiteral("Checking…"));
        run({QStringLiteral("warning"), id}, [this, id, name](bool ok, const QByteArray &text) {
            setBusy({});
            const QString said = QString::fromUtf8(text).trimmed();
            if (!ok) {
                note(said);
            } else if (said.isEmpty()) {
                close(id, name);
            } else {
                _ask = id;
                _question = said;
                _closing = true;
                list();
            }
        });
    }

    void close(const QString &id, const QString &name)
    {
        act(QStringLiteral("Saving and closing “%1”…").arg(name), {QStringLiteral("close"), id}, QStringLiteral("Saved and closed “%1”.").arg(name));
    }

    void list()
    {
        clear(_body);
        if (_sessions.isEmpty()) {
            auto *empty = new QLabel(QStringLiteral("Nothing saved yet."));
            empty->setAlignment(Qt::AlignCenter);
            empty->setEnabled(false);
            _body->addWidget(empty, 1);
            return;
        }
        for (const QJsonValue &s : std::as_const(_sessions)) {
            _body->addWidget(row(s.toObject()));
        }
        _body->addStretch();
    }

    QWidget *row(const QJsonObject &s)
    {
        const QString id = s[QLatin1String("id")].toString();
        const QString name = s[QLatin1String("name")].toString();
        const bool open = s[QLatin1String("open")].toBool();
        const bool here = id == hereId();
        auto *card = new Card(here);
        if (here) {
            card->setToolTip(QStringLiteral("This window"));
        }
        auto *lines = new QVBoxLayout(card);
        const auto button = [this](const QString &text, auto &&what) {
            auto *b = new QPushButton(text);
            b->setFixedWidth(b->fontMetrics().horizontalAdvance(text) + 26);
            connect(b, &QPushButton::clicked, this, what);
            return b;
        };

        if (_ask == id) {
            auto *question = new QLabel(_question);
            question->setWordWrap(true);
            question->setTextFormat(Qt::PlainText);
            lines->addWidget(question);
            auto *buttons = new QHBoxLayout;
            buttons->addStretch();
            buttons->addWidget(button(QStringLiteral("Cancel"), [this] {
                _ask.clear();
                list();
            }));
            buttons->addWidget(button(_closing ? QStringLiteral("Close") : QStringLiteral("Delete"), [this, id, name] {
                if (_closing) {
                    close(id, name);
                } else {
                    act(QStringLiteral("Deleting…"), {QStringLiteral("forget"), id}, {});
                }
            }));
            lines->addLayout(buttons);
            return card;
        }

        auto *top = new QHBoxLayout;
        if (open) {
            top->addWidget(new Dot);
        }
        auto *title = new Line(name);
        title->setFont(bold(font()));
        top->addWidget(title, 1);
        auto *trash = new QToolButton;
        trash->setIcon(QIcon::fromTheme(QStringLiteral("edit-delete")));
        trash->setToolTip(QStringLiteral("Delete from the list"));
        trash->setAutoRaise(true);
        connect(trash, &QToolButton::clicked, this, [this, id, name] {
            _ask = id;
            _question = QStringLiteral("Delete “%1” from the list?").arg(name);
            _closing = false;
            list();
        });
        top->addWidget(trash);
        lines->addLayout(top);

        auto *bottom = new QHBoxLayout;
        bottom->addWidget(new Line(s[QLatin1String("contents")].toString(), true), 1);
        if (open) {
            bottom->addWidget(button(QStringLiteral("Close"), [this, id, name] {
                checkClose(id, name);
            }));
        }
        if (!here) {
            bottom->addWidget(button(open ? QStringLiteral("Show") : QStringLiteral("Reopen"), [this, id, name, open] {
                act(QStringLiteral("Opening “%1”…").arg(name), {QStringLiteral("reopen"), id}, open ? QString() : QStringLiteral("“%1” is open again.").arg(name));
            }));
        }
        lines->addLayout(bottom);
        return card;
    }

    QString hereId() const
    {
        for (const QJsonValue &s : _sessions) {
            if (s[QLatin1String("window")].toVariant().toStringList() == here()) {
                return s[QLatin1String("id")].toString();
            }
        }
        return {};
    }

    Konsole::MainWindow *_window;
    QPushButton *_capture;
    QVBoxLayout *_body;
    QLabel *_note;
    QJsonArray _sessions;
    QByteArray _shown;
    /// The session being asked about, if any.
    QString _ask;
    QString _question;
    bool _closing = false;
    bool _busy = false;
    bool _naming = false;
    bool _reading = false;
};
}

/// Lets konsole-capture close one window when several share a process: Konsole keeps the tabs of
/// programs that were stopped from outside.
class WindowCloser : public QObject
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.kde.konsole.capture")

public:
    explicit WindowCloser(Konsole::MainWindow *window)
        : QObject(window)
        , _window(window)
    {
        const QString path = QStringLiteral("/KonsoleCapture/%1").arg(window->viewManager()->managerId());
        QDBusConnection::sessionBus().registerObject(path, this, QDBusConnection::ExportScriptableSlots);
    }

public Q_SLOTS:
    Q_SCRIPTABLE void closeTabs()
    {
        // Afterwards, so the caller gets its answer first.
        QTimer::singleShot(0, this, [this] {
            QList<QPointer<Konsole::Session>> all;
            for (Konsole::Session *s : _window->viewManager()->sessions()) {
                all.append(s);
            }
            for (const auto &s : std::as_const(all)) {
                if (s) {
                    s->closeInNormalWay();
                }
            }
        });
    }

private:
    Konsole::MainWindow *_window;
};

class CapturePlugin : public Konsole::IKonsolePlugin
{
    Q_OBJECT

public:
    CapturePlugin(QObject *parent, const QVariantList &args)
        : IKonsolePlugin(parent, args)
    {
        setName(QStringLiteral("KonsoleCapture"));
    }

    void createWidgetsForMainWindow(Konsole::MainWindow *window) override
    {
        auto *dock = new QDockWidget(QStringLiteral("Sessions"), window);
        dock->setObjectName(QStringLiteral("KonsoleCaptureDock"));
        dock->setAllowedAreas(Qt::LeftDockWidgetArea | Qt::RightDockWidgetArea);
        dock->setWidget(new Panel(window));
        dock->setVisible(false);
        window->addDockWidget(Qt::LeftDockWidgetArea, dock);
        new WindowCloser(window);
    }

    void activeViewChanged(Konsole::SessionController *, Konsole::MainWindow *) override
    {
    }

    QList<QAction *> menuBarActions(Konsole::MainWindow *window) const override
    {
        auto *dock = window->findChild<QDockWidget *>(QStringLiteral("KonsoleCaptureDock"));
        auto *show = new QAction(QStringLiteral("Show Sessions"), window);
        show->setCheckable(true);
        window->actionCollection()->addAction(QStringLiteral("show-capture-sessions"), show);
        // The menu alone doesn't make the shortcut work while the menu bar is hidden.
        window->addAction(show);
        window->actionCollection()->setDefaultShortcut(show, QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_F3));
        connect(show, &QAction::triggered, dock, &QDockWidget::setVisible);
        connect(dock, &QDockWidget::visibilityChanged, show, &QAction::setChecked);
        return {show};
    }
};

K_PLUGIN_CLASS_WITH_JSON(CapturePlugin, "panel.json")

#include "panel.moc"
