import os
import sys
from pathlib import Path

from PyQt5.QtCore import QObject, QUrl, pyqtProperty, pyqtSlot
from PyQt5.QtGui import QGuiApplication
from PyQt5.QtQuick import QQuickView

from . import backend, catalog

PAGES = {page["id"]: page for page in catalog.PAGES}


class Backend(QObject):
    """What the QML pages talk to; a thin layer over `backend`."""

    @pyqtProperty("QStringList", constant=True)
    def modes(self):
        return list(backend.MODES)

    @pyqtProperty(int, constant=True)
    def currentGridUnit(self):
        """The grid unit this session runs at: what the session script exported."""
        try:
            return int(float(os.environ.get("GRID_UNIT_PX", "")))
        except ValueError:
            return 8

    @pyqtSlot(result="QVariant")
    def pages(self):
        """The catalog pages that have at least one setting on this system."""
        installed = {}

        def read(schema):
            if schema not in installed:
                installed[schema] = backend.read_schema(schema)
            return installed[schema]

        return [{key: page[key] for key in ("id", "title", "subtitle")}
                for page in catalog.PAGES if backend.page_rows(page, read)]

    @pyqtSlot(str, result="QVariant")
    def rows(self, page):
        return backend.page_rows(PAGES[page])

    @pyqtSlot(str, str, str, "QVariant", result=bool)
    def setSetting(self, page, schema, key, value):
        for row in PAGES[page]["rows"]:
            if (row.get("schema"), row.get("key")) == (schema, key):
                return backend.set_setting(row, value)
        return False

    @pyqtSlot(str)
    def resetPage(self, page):
        backend.reset_page(PAGES[page])

    @pyqtSlot(str, result="QVariant")
    def session(self, key):
        return backend.read_session()[key]

    @pyqtSlot(str, "QVariant")
    def setSession(self, key, value):
        backend.write_session(key, value)


def main():
    app = QGuiApplication(sys.argv)
    app.setApplicationName("lomiri-tweak-tool")
    # UITK's MainView is an Item, which QQmlApplicationEngine would load but never show.
    view = QQuickView()
    view.setResizeMode(QQuickView.SizeRootObjectToView)
    # setContextProperty does not take ownership: without this reference the object is collected
    # at once and every page sees `backend` as null.
    backend = Backend()
    view.rootContext().setContextProperty("backend", backend)
    view.setSource(QUrl.fromLocalFile(str(Path(__file__).resolve().parent.parent / "qml" / "Main.qml")))
    if view.status() == QQuickView.Error:
        return 1
    view.setTitle("Lomiri Tweak Tool")
    view.show()
    return app.exec_()


if __name__ == "__main__":
    sys.exit(main())
